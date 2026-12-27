//! Coinbase keyless public market-data adapter (Advanced Trade market endpoints).
//!
//! History: GET https://api.coinbase.com/api/v3/brokerage/market/products/{id}/candles.
//! Trade history: GET /api/v3/brokerage/market/products/{id}/ticker?limit=<N> (public snapshot,
//! capped by the live endpoint at 100 trades per response; treated as recent-only).
//! Live: wss://advanced-trade-ws.coinbase.com market_trades channel. No API key, account or
//! signature is used. Coinbase's WebSocket candles channel uses 5-minute buckets only, so
//! OChart builds live bars directly from public trades; see the descriptor payload notes and
//! docs/adapters.md for the derived-bar limitations.

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

use ochart_core::{BarUpdate, ClosedBar, FormingBar, SeriesKey, Time, Timeframe, Trade, TradeSide};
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
use crate::parse::{
    BarStatus, RawBar, as_array, as_object, field, parse_json_limited, parse_json_text,
    parse_json_value, parse_rfc3339_ms, raw_bar_from_fields, seconds_to_ms, trade_from_values,
    updates_from_base, value_bool, value_f64, value_i64, value_str,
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
        .interval(
            Timeframe::H4,
            "ONE_HOUR",
            IntervalMode::Derived {
                base: Timeframe::H1,
            },
        )
        .interval(Timeframe::D1, "ONE_DAY", IntervalMode::Native)
        .interval(
            Timeframe::W1,
            "ONE_DAY",
            IntervalMode::Derived {
                base: Timeframe::D1,
            },
        )
        .history_note(
            "Advanced Trade GET /api/v3/brokerage/market/products/{id}/candles: up to 350 candles per request (newest first) with granularity ONE_MINUTE..ONE_DAY. H4 is aggregated from native H1 candles and W1 from native D1 candles (epoch-aligned OChart weekly buckets); 10,000 base bars allow at most 2,500 H4 bars or 1,428 W1 bars per fetch. Coinbase Exchange candles are not used.",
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
            "Coinbase public market data via api.coinbase.com and advanced-trade-ws.coinbase.com. Coinbase Market Data Terms apply; not affiliated with or endorsed by Coinbase.",
        )
        .docs_url("https://docs.cdp.coinbase.com/advanced-trade/reference/products/candles")
        .payload_notes(
            "REST candles are objects {start (Unix seconds string), low, high, open, close, volume} newest first with no closed flag; fetch_history derives forming from the cutoff. Live bars are built from market_trades trades (price, size, RFC3339 time) into OChart UTC buckets: open = first observed trade, high/low = extrema, close = last trade, volume = summed size. Trades observed from mid-bucket give a provisional forming bar; a closed bar built from trades seen since subscribing can be partial after connecting mid-bucket, so the app may replace it with REST history. Snapshot trades are limited to the newest bucket and at most 500 trades. Snapshot events replace that series' trade-built bucket state with trades from the newest bucket only (at most 500 trades per message), and a subscriptions acknowledgement for market_trades on the product resets the series state, so reconnect snapshots never add overlapping trades to an existing bucket; the forming bar after a mid-bucket reconnect still includes only trades observed in the snapshot and subsequent updates. WebSocket subscriptions acknowledge with a subscriptions channel and carry no closed flag; 5-minute WS candle buckets are not used.",
        )
        .build()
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

    fn reset_symbol(&self, venue: &str, symbol: &str) {
        let mut guard = self
            .states
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.retain(|key, _| !(key.venue() == venue && key.symbol() == symbol));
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
        })
    }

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

    fn parse_trade(
        value: &Value,
        expected_product: &str,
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
        let size = value_f64(field(object, "size", ID, "trade")?, ID, "trade size")?;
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

    fn parse_symbols_page(
        &self,
        body: &[u8],
    ) -> Result<(Vec<CanonicalSymbol>, Option<String>), AdapterError> {
        let value = parse_json_limited(body, ID, "products", MAX_SYMBOLS_PAGE_BYTES)?;
        let object = as_object(&value, ID, "products")?;
        if let Some(detail) = object.get("error").and_then(Value::as_str)
            && !detail.is_empty()
        {
            return Err(err(format!("Coinbase returned an error: {detail}")));
        }
        let products = as_array(field(object, "products", ID, "products")?, ID, "products")?;
        let mut candidates = Vec::new();
        for row in products {
            let entry = as_object(row, ID, "product")?;
            let status = value_str(field(entry, "status", ID, "product")?, ID, "product status")?;
            let trading_disabled = entry
                .get("trading_disabled")
                .map(|value| value_bool(value, ID, "product trading_disabled"))
                .transpose()?
                .unwrap_or(false);
            if status != "online" || trading_disabled {
                continue;
            }
            let base = value_str(
                field(entry, "base_currency_id", ID, "product")?,
                ID,
                "product base_currency_id",
            )?;
            let quote = value_str(
                field(entry, "quote_currency_id", ID, "product")?,
                ID,
                "product quote_currency_id",
            )?;
            let product_id = value_str(
                field(entry, "product_id", ID, "product")?,
                ID,
                "product product_id",
            )?;
            let display = format!("{base}/{quote}");
            if let Ok(candidate) =
                CanonicalSymbol::new(VENUE, product_id, product_id, display, base, quote)
            {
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
        Ok((candidates, next))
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
            return None;
        }
        let symbol = format!("{base}-{quote}");
        let display = format!("{base}/{quote}");
        Some(CanonicalSymbol::builtin(
            VENUE, &symbol, &symbol, &display, base, quote,
        ))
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
        let (symbols, _) = self.parse_symbols_page(body)?;
        Ok(finalize_symbols(self, symbols))
    }

    fn fetch_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let mut collected = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for _page in 0..MAX_SYMBOL_PAGES {
            if cancel.is_cancelled() {
                return Err(err("symbol discovery was cancelled"));
            }
            let mut url = format!(
                "{}/api/v3/brokerage/market/products?limit=250",
                self.rest_base
            );
            if let Some(current) = &cursor {
                url.push_str("&cursor=");
                url.push_str(&encode_query_value(current));
            }
            let url: Url = endpoint_url(url, ID, "products")?;
            let request = symbols_get(url, MAX_SYMBOLS_PAGE_BYTES);
            let response = send_symbols_request(self, client, &request, cancel, "products")?;
            let (symbols, next) = self.parse_symbols_page(&response.body)?;
            if collected.len().saturating_add(symbols.len()) > MAX_SYMBOLS * 2 {
                return Err(err(format!(
                    "products returned more than {} entries",
                    MAX_SYMBOLS * 2
                )));
            }
            collected.extend(symbols);
            match next {
                Some(next_cursor) => {
                    if !seen.insert(next_cursor.clone()) {
                        return Err(err("products pagination cursor repeated"));
                    }
                    cursor = Some(next_cursor);
                }
                None => return Ok(finalize_symbols(self, collected)),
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
        let Some(support) = self.descriptor.interval(timeframe) else {
            return 0;
        };
        history_cap_for(BASE_BAR_BUDGET, support.base_timeframe(), timeframe)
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
        updates_from_base(series, plan.base_timeframe, plan.target_timeframe, bars, ID)
    }

    fn live_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        let plan = plan_series(self, series)?;
        let url = endpoint_url(self.ws_base.clone(), ID, "ws")?;
        let subscribe = format!(
            "{{\"type\":\"subscribe\",\"product_ids\":[\"{}\"],\"channel\":\"market_trades\"}}",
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
                let Some(products) = subscriptions.get("market_trades") else {
                    continue;
                };
                let products = as_array(products, ID, "ws subscriptions market_trades")?;
                for product in products {
                    if value_str(product, ID, "ws subscriptions product")? == expected_product {
                        acknowledged = true;
                    }
                }
            }
            if acknowledged {
                self.trades.reset_symbol(VENUE, series.symbol());
            }
            return Ok(Vec::new());
        }
        match channel {
            Some("market_trades") => {}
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
                if let Some(trade) = Self::parse_trade(trade, expected_product)? {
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
                let Some(parsed) = Self::parse_trade(row, expected_product)? else {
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
            let Some(parsed) = Self::parse_trade(row, canonical.venue_symbol())? else {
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
    const DAY: i64 = 86_400_000;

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
        let mut candles = Vec::new();
        for day in (0..15).rev() {
            let time = (T0 / 1000) + day as i64 * 86_400;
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
        // 14 closed complete days produce two closed weeks; the 15th incomplete day is not
        // emitted because Advanced Trade candles carry no closed flag.
        assert_eq!(updates.len(), 2);
        match &updates[0] {
            BarUpdate::Closed(_, bar) => {
                assert_eq!(bar.time(), T0);
                assert_eq!(bar.open(), 100.0);
                assert_eq!(bar.close(), 106.5);
                assert_eq!(bar.volume(), 7.0);
            }
            other => panic!("expected closed, got {other:?}"),
        }
        assert!(matches!(&updates[1], BarUpdate::Closed(_, bar) if bar.time() == T0 + 7 * DAY));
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
        assert!(h4.url().to_string().contains("granularity=ONE_HOUR"));
        assert!(h4.url().to_string().contains("limit=13"));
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
        assert_eq!(custom.max_history_bars(Timeframe::H4), 2_500);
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
}
