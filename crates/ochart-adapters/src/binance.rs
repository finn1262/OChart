//! Binance keyless public market-data adapter (spot).
//!
//! Endpoints: https://data-api.binance.vision (REST) and wss://data-stream.binance.vision
//! (WebSocket), the market-data-only hosts. No API key, account or signature is used.

use ochart_core::{BarUpdate, SeriesKey, Time, Timeframe, Trade, TradeSide};
use ochart_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, Url};
use ochart_sdk::AdapterError;
use serde_json::Value;

use crate::adapter::{VenueAdapter, history_cap_for, plan_series, plan_trade_series};
use crate::descriptor::{
    AssetClass, IntervalMode, RateLimitSpec, TradeHistorySupport, VenueDescriptor,
    VenueDescriptorBuilder,
};
use crate::discovery::{
    MAX_SERVER_TIME_BODY_BYTES, MAX_SYMBOLS_BODY_BYTES, finalize_symbols, require_positive,
    require_success, server_time_get, symbols_get,
};
use crate::history::{
    HistoryThrottle, endpoint_url, fetch_history as fetch_history_shared,
    fetch_trade_history as fetch_trade_history_shared, history_get, page_base_count,
    validate_rest_base, validate_ws_base,
};
use crate::live::{LiveAggregator, dispatch_live};
use crate::parse::{
    BarStatus, RawBar, as_array, as_object, field, parse_json_limited, parse_json_text,
    parse_json_value, raw_bar_from_fields, trade_from_values, updates_from_base, value_bool,
    value_f64, value_i64, value_str,
};
use crate::subscription::LiveSubscription;
use crate::symbol::{
    CanonicalSymbol, default_symbols_from_table, find_default_symbol,
    has_valid_identifier_characters, split_quote_suffix,
};

const ID: &str = "binance";
const VENUE: &str = "BINANCE";
const REST_BASE: &str = "https://data-api.binance.vision";
const WS_BASE: &str = "wss://data-stream.binance.vision";
const PAGE_MAX: usize = 1_000;
const BASE_BAR_BUDGET: usize = 10_000;
/// Every quote asset observed on Binance's TRADING spot pairs; `split_quote_suffix`
/// prefers the longest suffix so overlapping quotes (USD/USD1/USDS/USDT) split cleanly.
const QUOTE_ASSETS: &[&str] = &[
    "USDT", "USDC", "FDUSD", "BUSD", "TUSD", "DAI", "USD", "BTC", "ETH", "BNB", "EUR", "TRY",
    "AED", "AEUR", "ARS", "AUD", "BIDR", "BKRW", "BRL", "BVND", "COP", "CZK", "DOGE", "DOT",
    "EURI", "GBP", "IDR", "IDRT", "JPY", "KZT", "MXN", "NGN", "PAX", "PLN", "RLUSD", "RON", "RUB",
    "SOL", "THB", "U", "UAH", "USD1", "USDP", "USDS", "USDSOLD", "UST", "VAI", "XRP", "ZAR",
];

const DEFAULT_SYMBOLS: &[(&str, &str, &str, &str, &str)] = &[
    ("BTCUSDT", "BTCUSDT", "BTC/USDT", "BTC", "USDT"),
    ("ETHUSDT", "ETHUSDT", "ETH/USDT", "ETH", "USDT"),
    ("SOLUSDT", "SOLUSDT", "SOL/USDT", "SOL", "USDT"),
    ("XRPUSDT", "XRPUSDT", "XRP/USDT", "XRP", "USDT"),
    ("BNBUSDT", "BNBUSDT", "BNB/USDT", "BNB", "USDT"),
    ("DOGEUSDT", "DOGEUSDT", "DOGE/USDT", "DOGE", "USDT"),
    ("ADAUSDT", "ADAUSDT", "ADA/USDT", "ADA", "USDT"),
    ("LINKUSDT", "LINKUSDT", "LINK/USDT", "LINK", "USDT"),
];

fn err(message: impl AsRef<str>) -> AdapterError {
    crate::parse::adapter_error(ID, message)
}

fn descriptor_builder() -> VenueDescriptorBuilder {
    VenueDescriptor::builder(ID, VENUE, "Binance", AssetClass::Crypto)
}

fn build_descriptor() -> Result<VenueDescriptor, AdapterError> {
    let rate = RateLimitSpec::new(
        "history",
        6_000,
        60_000,
        6_000.0,
        1.0,
        5.0,
        "Binance keyless limit: 6,000 request weight/min/IP; klines weigh 2-4. OChart self-imposes 1 req/s with burst 5 (at most 300 weight/min).",
    )?;
    descriptor_builder()
        .interval(Timeframe::M1, "1m", IntervalMode::Native)
        .interval(Timeframe::M5, "5m", IntervalMode::Native)
        .interval(Timeframe::M15, "15m", IntervalMode::Native)
        .interval(Timeframe::M30, "30m", IntervalMode::Native)
        .interval(Timeframe::H1, "1h", IntervalMode::Native)
        .interval(Timeframe::H4, "4h", IntervalMode::Native)
        .interval(Timeframe::D1, "1d", IntervalMode::Native)
        .interval(
            Timeframe::W1,
            "1d",
            IntervalMode::Derived {
                base: Timeframe::D1,
            },
        )
        .history_note(
            "GET /api/v3/klines on data-api.binance.vision: 1,000 bars per request, paged backwards with endTime. Binance native 1w candles open Monday 00:00 UTC and are not aligned with OChart epoch-aligned weekly buckets, so W1 is aggregated from native 1d candles (10,000 base bars give at most 1,428 weeks per fetch).",
        )
        .trade_feed(
            TradeHistorySupport::TimeRange { max_trades: 1_000 },
            "GET /api/v3/aggTrades (data-api.binance.vision): up to 1,000 aggregate trades per request, paged backwards with endTime. WS <symbol>@trade stream carries t (trade id), p (price), q (quantity), T (trade time ms) and m (buyer is maker: m=true means the aggressor sold).",
        )
        .rate_limit(rate)
        .terms_class(
            "Binance API Market Data Terms v1.0 (4 Dec 2026): CC BY-NC-SA 4.0, attribution and share-alike, non-commercial; commercial use needs a licence; live public display unconfirmed (#567). Keyless local instance only.",
        )
        .attribution_text(
            "Binance public market data via data-api.binance.vision and data-stream.binance.vision. Binance API Market Data Terms v1.0 apply; not affiliated with or endorsed by Binance.",
        )
        .docs_url("https://developers.binance.com/docs/binance-spot-api-docs")
        .payload_notes(
            "REST klines are positional arrays [openTime, open, high, low, close, volume, closeTime, quoteVolume, trades, ...]. WS kline events carry k.x (true = closed, false = forming); stream names use lower-case symbols (btcusdt@kline_1m). REST klines have no closed flag; fetch_history derives forming from the cutoff. Market-data-only hosts are used by default.",
        )
        .build()
}

/// Keyless Binance spot market-data adapter.
pub struct BinanceAdapter {
    descriptor: VenueDescriptor,
    rest_base: String,
    ws_base: String,
    throttle: HistoryThrottle,
    live: LiveAggregator,
}

impl BinanceAdapter {
    /// Creates the adapter with Binance's production keyless endpoints.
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
    /// [BinanceAdapter::new].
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
            live: LiveAggregator::new(ID),
        })
    }

    fn parse_kline_row(row: &Value) -> Result<RawBar, AdapterError> {
        let Some(fields) = row.as_array() else {
            return Err(err("kline row is not an array"));
        };
        let [open_time, open, high, low, close, volume, ..] = fields.as_slice() else {
            return Err(err("kline row has fewer than 6 fields"));
        };
        let time = value_i64(open_time, ID, "kline open time")?;
        let open = value_f64(open, ID, "kline open")?;
        let high = value_f64(high, ID, "kline high")?;
        let low = value_f64(low, ID, "kline low")?;
        let close = value_f64(close, ID, "kline close")?;
        let volume = value_f64(volume, ID, "kline volume")?;
        raw_bar_from_fields(
            time,
            [open, high, low, close, volume],
            BarStatus::Closed,
            ID,
            "kline",
        )
    }

    fn parse_klines(body: &[u8]) -> Result<Vec<RawBar>, AdapterError> {
        let value = parse_json_value(body, ID, "klines")?;
        let rows = as_array(&value, ID, "klines")?;
        let mut bars = Vec::with_capacity(rows.len());
        for row in rows {
            bars.push(Self::parse_kline_row(row)?);
        }
        Ok(bars)
    }
}

impl VenueAdapter for BinanceAdapter {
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
        let trimmed = input.trim();
        let compact: String = trimmed
            .chars()
            .filter(|character| *character != '/' && *character != '-')
            .collect::<String>()
            .to_ascii_uppercase();
        if !has_valid_identifier_characters(&compact, &[]) || compact.len() < 3 {
            return None;
        }
        let (base, quote) = split_quote_suffix(&compact, QUOTE_ASSETS)
            .unwrap_or_else(|| (compact.clone(), String::new()));
        let display = if quote.is_empty() {
            compact.clone()
        } else {
            format!("{base}/{quote}")
        };
        Some(CanonicalSymbol::builtin(
            VENUE, &compact, &compact, &display, &base, &quote,
        ))
    }

    fn symbols_request(&self) -> Option<HttpRequest> {
        let url = endpoint_url(
            format!("{}/api/v3/exchangeInfo", self.rest_base),
            ID,
            "exchangeInfo",
        )
        .ok()?;
        Some(symbols_get(url, MAX_SYMBOLS_BODY_BYTES))
    }

    fn parse_symbols(&self, body: &[u8]) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let value = parse_json_limited(body, ID, "exchangeInfo", MAX_SYMBOLS_BODY_BYTES)?;
        let object = as_object(&value, ID, "exchangeInfo")?;
        let rows = as_array(
            field(object, "symbols", ID, "exchangeInfo")?,
            ID,
            "exchangeInfo symbols",
        )?;
        let mut candidates = Vec::new();
        for row in rows {
            let entry = as_object(row, ID, "exchangeInfo symbol")?;
            let status = value_str(
                field(entry, "status", ID, "exchangeInfo symbol")?,
                ID,
                "status",
            )?;
            let spot_allowed = entry
                .get("isSpotTradingAllowed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if status != "TRADING" || !spot_allowed {
                continue;
            }
            let quote = value_str(
                field(entry, "quoteAsset", ID, "exchangeInfo symbol")?,
                ID,
                "quoteAsset",
            )?;
            if !QUOTE_ASSETS.contains(&quote) {
                continue;
            }
            let base = value_str(
                field(entry, "baseAsset", ID, "exchangeInfo symbol")?,
                ID,
                "baseAsset",
            )?;
            let symbol = value_str(
                field(entry, "symbol", ID, "exchangeInfo symbol")?,
                ID,
                "symbol",
            )?;
            let display = format!("{base}/{quote}");
            if let Ok(candidate) = CanonicalSymbol::new(VENUE, symbol, symbol, display, base, quote)
            {
                candidates.push(candidate);
            }
        }
        Ok(finalize_symbols(self, candidates))
    }

    fn server_time_request(&self) -> Option<HttpRequest> {
        let url = endpoint_url(format!("{}/api/v3/time", self.rest_base), ID, "time").ok()?;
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
        let server_time = value_i64(
            field(object, "serverTime", ID, "server time")?,
            ID,
            "serverTime",
        )?;
        require_positive(ID, server_time, "server time")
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
                "requested {limit} bars for {} but Binance can fetch at most {cap} bars for {}",
                series,
                series.timeframe().code()
            )));
        }
        let count = page_base_count(limit, plan.base_timeframe, plan.target_timeframe, PAGE_MAX);
        let mut url = format!(
            "{}/api/v3/klines?symbol={}&interval={}&limit={count}",
            self.rest_base,
            plan.canonical.venue_symbol(),
            plan.support.venue_interval()
        );
        if let Some(end) = end_time {
            url.push_str(&format!("&endTime={end}"));
        }
        let url: Url = endpoint_url(url, ID, "klines")?;
        Ok(history_get(url, ID))
    }

    fn parse_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        let plan = plan_series(self, series)?;
        let bars = Self::parse_klines(body)?;
        updates_from_base(series, plan.base_timeframe, plan.target_timeframe, bars, ID)
    }

    fn live_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        let plan = plan_series(self, series)?;
        let stream = format!(
            "{}@kline_{}",
            plan.canonical.venue_symbol().to_ascii_lowercase(),
            plan.support.venue_interval()
        );
        let url = endpoint_url(format!("{}/ws/{stream}", self.ws_base), ID, "ws")?;
        Ok(LiveSubscription::new(url, Vec::new(), Vec::new(), None))
    }

    fn handle_ws_message(
        &self,
        series: &SeriesKey,
        message: &str,
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        let plan = plan_series(self, series)?;
        let value = parse_json_text(message, ID, "ws")?;
        let object = as_object(&value, ID, "ws")?;
        let event = value_str(field(object, "e", ID, "ws")?, ID, "ws event type")?;
        if event == "error" {
            let detail = object
                .get("m")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(err(format!("venue error frame: {detail}")));
        }
        if event != "kline" {
            return Ok(Vec::new());
        }
        let symbol = value_str(field(object, "s", ID, "ws kline")?, ID, "ws kline symbol")?;
        let kline = field(object, "k", ID, "ws kline")?;
        let kline = as_object(kline, ID, "ws kline")?;
        let interval = value_str(field(kline, "i", ID, "ws kline")?, ID, "ws kline interval")?;
        if symbol != plan.canonical.venue_symbol() || interval != plan.support.venue_interval() {
            return Ok(Vec::new());
        }
        let time = value_i64(field(kline, "t", ID, "ws kline")?, ID, "ws kline open time")?;
        let open = value_f64(field(kline, "o", ID, "ws kline")?, ID, "ws kline open")?;
        let high = value_f64(field(kline, "h", ID, "ws kline")?, ID, "ws kline high")?;
        let low = value_f64(field(kline, "l", ID, "ws kline")?, ID, "ws kline low")?;
        let close = value_f64(field(kline, "c", ID, "ws kline")?, ID, "ws kline close")?;
        let volume = value_f64(field(kline, "v", ID, "ws kline")?, ID, "ws kline volume")?;
        let closed = value_bool(field(kline, "x", ID, "ws kline")?, ID, "ws kline x")?;
        let status = if closed {
            BarStatus::Closed
        } else {
            BarStatus::Forming
        };
        let raw = raw_bar_from_fields(
            time,
            [open, high, low, close, volume],
            status,
            ID,
            "ws kline",
        )?;
        dispatch_live(
            &self.live,
            series,
            plan.base_timeframe,
            plan.target_timeframe,
            raw,
        )
    }

    fn trade_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        let canonical = plan_trade_series(self, series)?;
        let stream = format!("{}@trade", canonical.venue_symbol().to_ascii_lowercase());
        let url = endpoint_url(format!("{}/ws/{stream}", self.ws_base), ID, "trade ws")?;
        Ok(LiveSubscription::new(url, Vec::new(), Vec::new(), None))
    }

    fn parse_ws_trades(
        &self,
        series: &SeriesKey,
        message: &str,
    ) -> Result<Vec<Trade>, AdapterError> {
        let canonical = plan_trade_series(self, series)?;
        let value = parse_json_text(message, ID, "ws trade")?;
        let object = as_object(&value, ID, "ws trade")?;
        let event = value_str(field(object, "e", ID, "ws trade")?, ID, "ws trade event")?;
        if event == "error" {
            let detail = object
                .get("m")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(err(format!("venue error frame: {detail}")));
        }
        if event != "trade" {
            return Ok(Vec::new());
        }
        let symbol = value_str(field(object, "s", ID, "ws trade")?, ID, "ws trade symbol")?;
        if symbol != canonical.venue_symbol() {
            return Ok(Vec::new());
        }
        // Live trade ids (t) and aggregate-trade ids (a) are unrelated sequences; namespace
        // them so the tick builder never mistakes an id collision for an overlapping fill.
        let id = format!(
            "t:{}",
            value_i64(field(object, "t", ID, "ws trade")?, ID, "ws trade id")?
        );
        let price = value_f64(field(object, "p", ID, "ws trade")?, ID, "ws trade price")?;
        let quantity = value_f64(field(object, "q", ID, "ws trade")?, ID, "ws trade quantity")?;
        let time = value_i64(field(object, "T", ID, "ws trade")?, ID, "ws trade time")?;
        let maker = value_bool(field(object, "m", ID, "ws trade")?, ID, "ws trade maker")?;
        let side = if maker {
            TradeSide::Sell
        } else {
            TradeSide::Buy
        };
        Ok(vec![trade_from_values(
            ID,
            time,
            price,
            quantity,
            Some(side),
            Some(id),
        )?])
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
        if limit > PAGE_MAX {
            return Err(err(format!(
                "requested {limit} trades but Binance aggTrades returns at most {PAGE_MAX} trades per request"
            )));
        }
        let mut url = format!(
            "{}/api/v3/aggTrades?symbol={}&limit={limit}",
            self.rest_base,
            canonical.venue_symbol()
        );
        if let Some(end) = end_time {
            url.push_str(&format!("&endTime={end}"));
        }
        let url: Url = endpoint_url(url, ID, "aggTrades")?;
        Ok(history_get(url, ID))
    }

    fn parse_trade_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<Trade>, AdapterError> {
        let _ = plan_trade_series(self, series)?;
        let value = parse_json_value(body, ID, "aggTrades")?;
        let rows = as_array(&value, ID, "aggTrades")?;
        let mut trades = Vec::with_capacity(rows.len());
        for row in rows {
            let entry = as_object(row, ID, "aggTrade")?;
            let id = format!(
                "a:{}",
                value_i64(field(entry, "a", ID, "aggTrade")?, ID, "aggTrade id")?
            );
            let price = value_f64(field(entry, "p", ID, "aggTrade")?, ID, "aggTrade price")?;
            let quantity = value_f64(field(entry, "q", ID, "aggTrade")?, ID, "aggTrade quantity")?;
            let time = value_i64(field(entry, "T", ID, "aggTrade")?, ID, "aggTrade time")?;
            let maker = value_bool(field(entry, "m", ID, "aggTrade")?, ID, "aggTrade maker")?;
            let side = if maker {
                TradeSide::Sell
            } else {
                TradeSide::Buy
            };
            trades.push(trade_from_values(
                ID,
                time,
                price,
                quantity,
                Some(side),
                Some(id),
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
    use ochart_core::Timeframe;

    const T0: i64 = 1_767_225_600_000;
    const MINUTE: i64 = 60_000;
    const DAY: i64 = 86_400_000;

    fn adapter() -> BinanceAdapter {
        BinanceAdapter::new().expect("binance adapter")
    }

    fn key(timeframe: Timeframe) -> SeriesKey {
        SeriesKey::new("BINANCE", "BTCUSDT", timeframe).expect("series")
    }

    fn history_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/binance/history.json")
    }

    fn ws_kline_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/binance/ws_kline.json")
    }

    fn ws_trade_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/binance/ws_trade.json")
    }

    fn kline_row(time: i64, open: f64, high: f64, low: f64, close: f64, volume: f64) -> Value {
        serde_json::json!([
            time,
            format!("{open}"),
            format!("{high}"),
            format!("{low}"),
            format!("{close}"),
            format!("{volume}"),
            time + MINUTE - 1,
            "0",
            1,
            "0",
            "0",
            "0"
        ])
    }

    fn daily_history(days: usize) -> Vec<u8> {
        let mut rows = Vec::new();
        for day in 0..days {
            let time = T0 + day as i64 * DAY;
            let open = 100.0 + day as f64;
            rows.push(kline_row(
                time,
                open,
                open + 2.0,
                open - 1.0,
                open + 0.5,
                1.0,
            ));
        }
        serde_json::to_vec(&Value::Array(rows)).expect("json")
    }

    fn daily_ws_event(day: i64, closed: bool) -> String {
        let time = T0 + day * DAY;
        let open = 100.0 + day as f64;
        serde_json::json!({
            "e": "kline",
            "E": time + DAY - 1,
            "s": "BTCUSDT",
            "k": {
                "t": time,
                "T": time + DAY - 1,
                "s": "BTCUSDT",
                "i": "1d",
                "o": format!("{open}"),
                "c": format!("{}", open + 0.5),
                "h": format!("{}", open + 2.0),
                "l": format!("{}", open - 1.0),
                "v": "1.0",
                "x": closed
            }
        })
        .to_string()
    }

    #[test]
    fn history_fixture_parses_closed_klines() {
        let updates = adapter()
            .parse_history(&key(Timeframe::M1), history_fixture().as_bytes())
            .expect("parse history");
        assert_eq!(updates.len(), 10);
        for (index, update) in updates.iter().enumerate() {
            match update {
                BarUpdate::Closed(series, bar) => {
                    assert_eq!(series.venue(), "BINANCE");
                    assert_eq!(series.symbol(), "BTCUSDT");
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
    fn ws_kline_fixture_forms_and_closed_variant_closes() {
        let series = key(Timeframe::M1);
        let forming = adapter()
            .handle_ws_message(&series, ws_kline_fixture())
            .expect("ws forming");
        assert_eq!(forming.len(), 1);
        match &forming[0] {
            BarUpdate::Forming(series, bar) => {
                assert_eq!(series.venue(), "BINANCE");
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert_eq!(bar.open(), 109.0);
                assert_eq!(bar.high(), 111.5);
                assert_eq!(bar.low(), 107.5);
                assert_eq!(bar.close(), 109.75);
                assert_eq!(bar.volume(), 19.0);
            }
            other => panic!("expected forming, got {other:?}"),
        }

        let closed_text = ws_kline_fixture().replace("\"x\": false", "\"x\": true");
        assert_ne!(closed_text, ws_kline_fixture());
        let closed = adapter()
            .handle_ws_message(&series, &closed_text)
            .expect("ws closed");
        assert!(matches!(&closed[0], BarUpdate::Closed(_, bar) if bar.time() == T0 + 9 * MINUTE));
    }

    #[test]
    fn ws_trade_fixture_is_ignored() {
        let updates = adapter()
            .handle_ws_message(&key(Timeframe::M1), ws_trade_fixture())
            .expect("trade ignored");
        assert!(updates.is_empty());
    }

    #[test]
    fn malformed_history_and_ws_payloads_are_rejected() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        for body in [
            &b""[..],
            b"not json",
            b"{}",
            b"[1]",
            b"[[]]",
            br#"[["x","1","2","1","1","1"]]"#,
            br#"[["10","1","0.5","0.2","0.4","1"]]"#,
            br#"[["10","NaN","2","0.5","1","1"]]"#,
            br#"[["10","1","2","0.5","-1","1"]]"#,
        ] {
            assert!(adapter.parse_history(&series, body).is_err(), "{body:?}");
        }
        let huge = vec![b' '; MAX_HISTORY_BODY_BYTES + 1];
        assert!(adapter.parse_history(&series, &huge).is_err());

        for message in [
            "",
            "not json",
            "{}",
            r#"{"e":"kline","s":"BTCUSDT","k":{}}"#,
            r#"{"e":"kline","s":"BTCUSDT","k":{"i":"1m","t":1,"o":"1","h":"2","l":"0.5","c":"1","v":"1","x":"yes"}}"#,
            r#"{"e":"kline","s":"BTCUSDT","k":{"i":"1m","t":1,"o":"1","h":"0.5","l":"2","c":"1","v":"1","x":false}}"#,
            r#"{"e":"error","m":"bad"}"#,
        ] {
            assert!(
                adapter.handle_ws_message(&series, message).is_err(),
                "{message}"
            );
        }
        let other_symbol = r#"{"e":"kline","s":"ETHUSDT","k":{"i":"1m","t":1,"o":"1","h":"2","l":"0.5","c":"1","v":"1","x":false}}"#;
        assert!(
            adapter
                .handle_ws_message(&series, other_symbol)
                .expect("unrelated")
                .is_empty()
        );
        let other_interval = r#"{"e":"kline","s":"BTCUSDT","k":{"i":"5m","t":1,"o":"1","h":"2","l":"0.5","c":"1","v":"1","x":false}}"#;
        assert!(
            adapter
                .handle_ws_message(&series, other_interval)
                .expect("unrelated")
                .is_empty()
        );
    }

    #[test]
    fn symbol_mapping_and_validation() {
        let adapter = adapter();
        let btc = adapter.canonical_symbol("btc/usdt").expect("default");
        assert_eq!(btc.symbol(), "BTCUSDT");
        assert_eq!(btc.venue(), "BINANCE");
        assert_eq!(btc.display_name(), "BTC/USDT");
        assert_eq!(btc.base(), "BTC");
        assert_eq!(btc.quote(), "USDT");
        let generic = adapter.canonical_symbol("pepeusdt").expect("generic");
        assert_eq!(generic.symbol(), "PEPEUSDT");
        assert_eq!(generic.base(), "PEPE");
        assert_eq!(generic.quote(), "USDT");
        assert!(adapter.canonical_symbol("?bad").is_none());
        let lowercase = SeriesKey::new("BINANCE", "btcusdt", Timeframe::M1).expect("key");
        assert!(adapter.validate_series(&lowercase).is_err());
        let other_venue = SeriesKey::new("BYBIT", "BTCUSDT", Timeframe::M1).expect("key");
        assert!(adapter.validate_series(&other_venue).is_err());
        for symbol in adapter.default_symbols() {
            let series = symbol.series_key(Timeframe::H1).expect("series");
            adapter.validate_series(&series).expect("valid default");
        }
    }

    #[test]
    fn weekly_history_is_aggregated_from_native_days() {
        let adapter = adapter();
        let updates = adapter
            .parse_history(&key(Timeframe::W1), &daily_history(14))
            .expect("weekly history");
        assert_eq!(updates.len(), 2);
        match &updates[0] {
            BarUpdate::Closed(series, bar) => {
                assert_eq!(series.timeframe(), Timeframe::W1);
                assert_eq!(bar.time(), T0);
                assert_eq!(Timeframe::W1.bucket_start(bar.time()), Some(bar.time()));
                assert_eq!(bar.open(), 100.0);
                assert_eq!(bar.high(), 108.0);
                assert_eq!(bar.low(), 99.0);
                assert_eq!(bar.close(), 106.5);
                assert_eq!(bar.volume(), 7.0);
            }
            other => panic!("expected closed week, got {other:?}"),
        }
        match &updates[1] {
            BarUpdate::Closed(_, bar) => {
                assert_eq!(bar.time(), T0 + 7 * DAY);
                assert_eq!(bar.open(), 107.0);
                assert_eq!(bar.close(), 113.5);
            }
            other => panic!("expected closed week, got {other:?}"),
        }
    }

    #[test]
    fn weekly_live_updates_aggregate_closed_days_and_gap_drops_partial() {
        let adapter = adapter();
        let series = key(Timeframe::W1);
        let mut all = Vec::new();
        for day in 0..7 {
            all.extend(
                adapter
                    .handle_ws_message(&series, &daily_ws_event(day, true))
                    .expect("daily event"),
            );
        }
        let closed: Vec<_> = all
            .iter()
            .filter_map(|update| match update {
                BarUpdate::Closed(_, bar) => Some(*bar),
                BarUpdate::Forming(..) => None,
            })
            .collect();
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].time(), T0);
        assert_eq!(closed[0].close(), 106.5);
        assert_eq!(closed[0].volume(), 7.0);

        let forming = adapter
            .handle_ws_message(&series, &daily_ws_event(7, false))
            .expect("forming day");
        assert_eq!(forming.len(), 1);
        match &forming[0] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), T0 + 7 * DAY);
                assert_eq!(bar.open(), 107.0);
                assert_eq!(bar.volume(), 1.0);
            }
            other => panic!("expected forming week, got {other:?}"),
        }
    }

    #[test]
    fn history_request_builds_bounded_url_and_caps() {
        let adapter = BinanceAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9")
            .expect("endpoints");
        let series = key(Timeframe::M1);
        let request = adapter
            .history_request(&series, 5, Some(123))
            .expect("request");
        assert_eq!(
            request.url().to_string(),
            "http://127.0.0.1:9/api/v3/klines?symbol=BTCUSDT&interval=1m&limit=6&endTime=123"
        );
        assert_eq!(request.timeout_ms(), crate::history::HISTORY_TIMEOUT_MS);
        assert_eq!(request.max_response_bytes(), MAX_HISTORY_BODY_BYTES);
        let latest = adapter.history_request(&series, 1, None).expect("latest");
        assert!(latest.url().to_string().ends_with("limit=2"));
        assert!(!latest.url().to_string().contains("endTime="));

        let weekly = adapter
            .history_request(&key(Timeframe::W1), 1, None)
            .expect("weekly request");
        assert!(weekly.url().to_string().contains("interval=1d"));
        assert!(weekly.url().to_string().contains("limit=15"));

        assert!(adapter.history_request(&series, 0, None).is_err());
        assert!(adapter.history_request(&series, 10_001, None).is_err());
        assert!(
            adapter
                .history_request(&key(Timeframe::W1), 1_429, None)
                .is_err()
        );
        assert!(
            adapter
                .history_request(&key(Timeframe::W1), 1_428, None)
                .is_ok()
        );
        assert_eq!(adapter.max_history_bars(Timeframe::M1), 10_000);
        assert_eq!(adapter.max_history_bars(Timeframe::W1), 1_428);

        let subscription = adapter.live_subscription(&series).expect("ws");
        assert_eq!(
            subscription.ws_url.to_string(),
            "ws://127.0.0.1:9/ws/btcusdt@kline_1m"
        );
        assert!(subscription.subscribe_messages.is_empty());
        assert!(subscription.headers.is_empty());
        let weekly_sub = adapter
            .live_subscription(&key(Timeframe::W1))
            .expect("weekly ws");
        assert_eq!(
            weekly_sub.ws_url.to_string(),
            "ws://127.0.0.1:9/ws/btcusdt@kline_1d"
        );
        assert!(BinanceAdapter::with_endpoints("ftp://x", "ws://x").is_err());
        assert!(BinanceAdapter::with_endpoints("http://x", "http://x").is_err());
    }

    #[test]
    fn trade_feed_subscription_parsers_and_request_are_honest() {
        let adapter = BinanceAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9")
            .expect("endpoints");
        let series = key(Timeframe::Ticks(10));
        adapter.validate_series(&series).expect("tick series");
        let sub = adapter.trade_subscription(&series).expect("trade sub");
        assert_eq!(sub.ws_url.to_string(), "ws://127.0.0.1:9/ws/btcusdt@trade");
        assert!(sub.subscribe_messages.is_empty());
        let trades = adapter
            .parse_ws_trades(&series, ws_trade_fixture())
            .expect("ws trades");
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].time(), 1_767_226_170_000);
        assert_eq!(trades[0].price(), 109.5);
        assert_eq!(trades[0].quantity(), 0.1);
        assert_eq!(trades[0].side(), Some(TradeSide::Sell));
        assert_eq!(trades[0].id(), Some("t:1"));
        let other_symbol = ws_trade_fixture().replace("BTCUSDT", "ETHUSDT");
        assert!(
            adapter
                .parse_ws_trades(&series, &other_symbol)
                .expect("other symbol")
                .is_empty()
        );
        assert!(adapter.parse_ws_trades(&series, "not json").is_err());
        let history = adapter
            .parse_trade_history(
                &series,
                include_str!("../../../fixtures/providers/binance/trade_history.json").as_bytes(),
            )
            .expect("trade history");
        assert_eq!(history.len(), 4);
        assert_eq!(history[0].id(), Some("a:1"));
        assert_eq!(history[0].side(), Some(TradeSide::Buy));
        assert_eq!(history[1].side(), Some(TradeSide::Sell));
        assert_eq!(history[3].time(), 1_767_226_144_000);
        assert_eq!(history[3].id(), Some("a:4"));
        let request = adapter
            .trade_history_request(&series, 1_000, Some(1_767_226_144_000))
            .expect("request");
        assert_eq!(
            request.url().to_string(),
            "http://127.0.0.1:9/api/v3/aggTrades?symbol=BTCUSDT&limit=1000&endTime=1767226144000"
        );
        assert!(adapter.trade_history_request(&series, 1_001, None).is_err());
        assert!(adapter.trade_history_request(&series, 0, None).is_err());
        assert_eq!(
            adapter.descriptor().trade_history(),
            TradeHistorySupport::TimeRange { max_trades: 1_000 }
        );
        assert!(
            adapter
                .descriptor()
                .trade_history_note()
                .contains("aggTrades")
        );
        assert!(
            adapter
                .handle_ws_message(&series, ws_trade_fixture())
                .is_err()
        );
        assert!(
            adapter
                .validate_series(
                    &SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::Ticks(0)).expect("key")
                )
                .is_err()
        );
    }
}
