//! OKX keyless public market-data adapter.
//!
//! Endpoints: https://www.okx.com (REST v5 market history-candles) and
//! wss://ws.okx.com/ws/v5/business (candlestick channel). No API key, account or signature
//! is used. Daily and weekly requests use the UTC-aligned variants (1Dutc) because OKX's
//! default 1D bar opens at 00:00 UTC+8.

use ochart_core::{BarUpdate, SeriesKey, Time, Timeframe, Trade, TradeSide};
use ochart_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, Url};
use ochart_sdk::AdapterError;
use serde_json::{Map, Value};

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
use crate::live::{LiveAggregator, dispatch_live};
use crate::parse::{
    BarStatus, RawBar, as_array, as_object, field, parse_json_limited, parse_json_text,
    parse_json_value, raw_bar_from_fields, trade_from_values, updates_from_base, value_f64,
    value_i64, value_str,
};
use crate::subscription::LiveSubscription;
use crate::symbol::{
    CanonicalSymbol, default_symbols_from_table, find_default_symbol,
    has_valid_identifier_characters,
};

const ID: &str = "okx";
const VENUE: &str = "OKX";
const REST_BASE: &str = "https://www.okx.com";
const WS_BASE: &str = "wss://ws.okx.com";
const PAGE_MAX: usize = 300;
const TRADE_PAGE_MAX: usize = 500;
const BASE_BAR_BUDGET: usize = 10_000;
const KEEPALIVE_MS: u64 = 25_000;
const KEEPALIVE_TEXT: &str = "ping";

const DEFAULT_SYMBOLS: &[(&str, &str, &str, &str, &str)] = &[
    ("BTC-USDT", "BTC-USDT", "BTC/USDT", "BTC", "USDT"),
    ("ETH-USDT", "ETH-USDT", "ETH/USDT", "ETH", "USDT"),
    ("SOL-USDT", "SOL-USDT", "SOL/USDT", "SOL", "USDT"),
    ("XRP-USDT", "XRP-USDT", "XRP/USDT", "XRP", "USDT"),
    ("DOGE-USDT", "DOGE-USDT", "DOGE/USDT", "DOGE", "USDT"),
    ("ADA-USDT", "ADA-USDT", "ADA/USDT", "ADA", "USDT"),
    ("AVAX-USDT", "AVAX-USDT", "AVAX/USDT", "AVAX", "USDT"),
    ("LINK-USDT", "LINK-USDT", "LINK/USDT", "LINK", "USDT"),
];

fn err(message: impl AsRef<str>) -> AdapterError {
    crate::parse::adapter_error(ID, message)
}

fn descriptor_builder() -> VenueDescriptorBuilder {
    VenueDescriptor::builder(ID, VENUE, "OKX", AssetClass::Crypto)
}

fn build_descriptor() -> Result<VenueDescriptor, AdapterError> {
    let rate = RateLimitSpec::new(
        "history-candles",
        20,
        2_000,
        20.0,
        2.0,
        4.0,
        "OKX keyless limits: history-candles 20 req/2 s, candles 40 req/2 s. OChart uses history-candles paginated with after at 2 req/s with burst 4.",
    )?;
    descriptor_builder()
        .interval(Timeframe::M1, "1m", IntervalMode::Native)
        .interval(Timeframe::M5, "5m", IntervalMode::Native)
        .interval(Timeframe::M15, "15m", IntervalMode::Native)
        .interval(Timeframe::M30, "30m", IntervalMode::Native)
        .interval(Timeframe::H1, "1H", IntervalMode::Native)
        .interval(Timeframe::H4, "4H", IntervalMode::Native)
        .interval(Timeframe::D1, "1Dutc", IntervalMode::Native)
        .interval(
            Timeframe::W1,
            "1Dutc",
            IntervalMode::Derived {
                base: Timeframe::D1,
            },
        )
        .history_note(
            "GET /api/v5/market/history-candles: 300 bars per request (newest first), paginated backwards with after. Default 1D bars open at 00:00 UTC+8 and native 1Wutc opens Monday 00:00 UTC, so D1 uses 1Dutc and W1 is aggregated from 1Dutc (10,000 base bars give at most 1,428 weeks per fetch).",
        )
        .trade_feed(
            TradeHistorySupport::Recent { max_trades: 500 },
            "GET /api/v5/market/trades?instType=SPOT: latest up to 500 trades per request; there is no end-time cursor, so older tick history cannot be paged. WS channel trades (arg.instId) rows carry tradeId, px, sz, side (buy/sell) and ts (ms).",
        )
        .rate_limit(rate)
        .terms_class(
            "OKX API Agreement section 9.4: personal non-commercial use; no resale, redistribution, publication or display to third parties without written consent; applies equally to public endpoints. Keyless local instance only.",
        )
        .attribution_text(
            "OKX public market data via www.okx.com and ws.okx.com. OKX API Agreement applies; not affiliated with or endorsed by OKX.",
        )
        .docs_url("https://www.okx.com/docs-v5/en/")
        .payload_notes(
            "Candles are positional strings [ts, open, high, low, close, volume, volCcy, volCcyQuote, confirm] newest first; confirm is 1 for a closed bar and 0 for a forming bar. WS candle channel frames carry the same rows and are acknowledged with event=subscribe; the server answers text ping with pong. Use 1Dutc and 4H/1H codes; 1D defaults to UTC+8 boundaries.",
        )
        .build()
}

/// Keyless OKX market-data adapter.
pub struct OkxAdapter {
    descriptor: VenueDescriptor,
    rest_base: String,
    ws_base: String,
    throttle: HistoryThrottle,
    live: LiveAggregator,
}

impl OkxAdapter {
    /// Creates the adapter with OKX's production keyless endpoints.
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
    /// [OkxAdapter::new].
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

    fn parse_candle_row(row: &Value) -> Result<RawBar, AdapterError> {
        let Some(fields) = row.as_array() else {
            return Err(err("candle row is not an array"));
        };
        let [ts, open, high, low, close, volume, _, _, confirm, ..] = fields.as_slice() else {
            return Err(err("candle row has fewer than 9 fields"));
        };
        let time = value_i64(ts, ID, "candle timestamp")?;
        let open = value_f64(open, ID, "candle open")?;
        let high = value_f64(high, ID, "candle high")?;
        let low = value_f64(low, ID, "candle low")?;
        let close = value_f64(close, ID, "candle close")?;
        let volume = value_f64(volume, ID, "candle volume")?;
        let confirm = value_str(confirm, ID, "candle confirm")?;
        let status = match confirm {
            "1" => BarStatus::Closed,
            "0" => BarStatus::Forming,
            other => {
                return Err(err(format!(
                    "unexpected candle confirm value '{other}' (expected 0 or 1)"
                )));
            }
        };
        raw_bar_from_fields(time, [open, high, low, close, volume], status, ID, "candle")
    }

    fn check_error_frame(object: &Map<String, Value>) -> Result<(), AdapterError> {
        if object.get("event").and_then(Value::as_str) == Some("error") {
            let code = object.get("code").and_then(Value::as_str).unwrap_or("?");
            let message = object.get("msg").and_then(Value::as_str).unwrap_or("error");
            return Err(err(format!("OKX error event {code}: {message}")));
        }
        Ok(())
    }
}

impl VenueAdapter for OkxAdapter {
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
            format!("{}/api/v5/public/instruments?instType=SPOT", self.rest_base),
            ID,
            "instruments",
        )
        .ok()?;
        Some(symbols_get(url, MAX_SYMBOLS_PAGE_BYTES))
    }

    fn parse_symbols(&self, body: &[u8]) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let value = parse_json_limited(body, ID, "instruments", MAX_SYMBOLS_PAGE_BYTES)?;
        let object = as_object(&value, ID, "instruments")?;
        let code = value_str(
            field(object, "code", ID, "instruments")?,
            ID,
            "instruments code",
        )?;
        if code != "0" {
            let message = object
                .get("msg")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(err(format!("OKX returned code {code}: {message}")));
        }
        let data = as_array(
            field(object, "data", ID, "instruments")?,
            ID,
            "instruments data",
        )?;
        let mut candidates = Vec::new();
        for row in data {
            let entry = as_object(row, ID, "instruments item")?;
            let state = value_str(field(entry, "state", ID, "instruments item")?, ID, "state")?;
            if state != "live" {
                continue;
            }
            let base = value_str(
                field(entry, "baseCcy", ID, "instruments item")?,
                ID,
                "baseCcy",
            )?;
            let quote = value_str(
                field(entry, "quoteCcy", ID, "instruments item")?,
                ID,
                "quoteCcy",
            )?;
            let inst_id = value_str(
                field(entry, "instId", ID, "instruments item")?,
                ID,
                "instId",
            )?;
            let display = format!("{base}/{quote}");
            if let Ok(candidate) =
                CanonicalSymbol::new(VENUE, inst_id, inst_id, display, base, quote)
            {
                candidates.push(candidate);
            }
        }
        Ok(finalize_symbols(self, candidates))
    }

    fn server_time_request(&self) -> Option<HttpRequest> {
        let url =
            endpoint_url(format!("{}/api/v5/public/time", self.rest_base), ID, "time").ok()?;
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
        let code = value_str(
            field(object, "code", ID, "server time")?,
            ID,
            "server time code",
        )?;
        if code != "0" {
            let message = object
                .get("msg")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(err(format!("OKX returned code {code}: {message}")));
        }
        let data = as_array(
            field(object, "data", ID, "server time")?,
            ID,
            "server time data",
        )?;
        let first = data
            .first()
            .ok_or_else(|| err("server time: data array is empty"))?;
        let entry = as_object(first, ID, "server time data")?;
        let ts = value_i64(field(entry, "ts", ID, "server time")?, ID, "server time ts")?;
        require_positive(ID, ts, "server time")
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
                "requested {limit} bars for {} but OKX can fetch at most {cap} bars for {}",
                series,
                series.timeframe().code()
            )));
        }
        let count = page_base_count(limit, plan.base_timeframe, plan.target_timeframe, PAGE_MAX);
        let mut url = format!(
            "{}/api/v5/market/history-candles?instId={}&bar={}&limit={count}",
            self.rest_base,
            plan.canonical.venue_symbol(),
            plan.support.venue_interval()
        );
        if let Some(end) = end_time {
            url.push_str(&format!("&after={end}"));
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
        let code = value_str(field(object, "code", ID, "candles")?, ID, "candles code")?;
        if code != "0" {
            let message = object
                .get("msg")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(err(format!("OKX returned code {code}: {message}")));
        }
        let data = as_array(field(object, "data", ID, "candles")?, ID, "candles data")?;
        let mut bars = Vec::with_capacity(data.len());
        for row in data {
            bars.push(Self::parse_candle_row(row)?);
        }
        updates_from_base(series, plan.base_timeframe, plan.target_timeframe, bars, ID)
    }

    fn live_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        let plan = plan_series(self, series)?;
        let url = endpoint_url(format!("{}/ws/v5/business", self.ws_base), ID, "ws")?;
        let channel = format!("candle{}", plan.support.venue_interval());
        let subscribe = format!(
            "{{\"op\":\"subscribe\",\"args\":[{{\"channel\":\"{channel}\",\"instId\":\"{}\"}}]}}",
            plan.canonical.venue_symbol()
        );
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
        Self::check_error_frame(object)?;
        if object.contains_key("event") {
            return Ok(Vec::new());
        }
        let Some(arg) = object.get("arg") else {
            return Err(err("ws frame is missing the arg object"));
        };
        let arg = as_object(arg, ID, "ws arg")?;
        let channel = arg.get("channel").and_then(Value::as_str).unwrap_or("");
        let inst_id = arg.get("instId").and_then(Value::as_str).unwrap_or("");
        let expected_channel = format!("candle{}", plan.support.venue_interval());
        if channel != expected_channel || inst_id != plan.canonical.venue_symbol() {
            return Ok(Vec::new());
        }
        let data = as_array(
            field(object, "data", ID, "ws candles")?,
            ID,
            "ws candles data",
        )?;
        let mut updates = Vec::new();
        for row in data {
            let raw = Self::parse_candle_row(row)?;
            updates.extend(dispatch_live(
                &self.live,
                series,
                plan.base_timeframe,
                plan.target_timeframe,
                raw,
            )?);
        }
        Ok(updates)
    }

    fn keepalive_message(&self) -> Option<&'static str> {
        Some(KEEPALIVE_TEXT)
    }

    fn trade_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        let canonical = plan_trade_series(self, series)?;
        let url = endpoint_url(format!("{}/ws/v5/public", self.ws_base), ID, "trade ws")?;
        let subscribe = format!(
            "{{\"op\":\"subscribe\",\"args\":[{{\"channel\":\"trades\",\"instId\":\"{}\"}}]}}",
            canonical.venue_symbol()
        );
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
        Self::check_error_frame(object)?;
        if object.contains_key("event") {
            return Ok(Vec::new());
        }
        let Some(arg) = object.get("arg") else {
            return Err(err("ws trade frame is missing the arg object"));
        };
        let arg = as_object(arg, ID, "ws trade arg")?;
        let channel = arg.get("channel").and_then(Value::as_str).unwrap_or("");
        let inst_id = arg.get("instId").and_then(Value::as_str).unwrap_or("");
        if channel != "trades" || inst_id != canonical.venue_symbol() {
            return Ok(Vec::new());
        }
        let data = as_array(field(object, "data", ID, "ws trade")?, ID, "ws trade data")?;
        let mut trades = Vec::with_capacity(data.len());
        for row in data {
            let entry = as_object(row, ID, "ws trade row")?;
            if let Some(row_inst) = entry.get("instId").and_then(Value::as_str)
                && row_inst != canonical.venue_symbol()
            {
                continue;
            }
            let id = value_str(
                field(entry, "tradeId", ID, "ws trade row")?,
                ID,
                "ws trade tradeId",
            )?;
            let price = value_f64(field(entry, "px", ID, "ws trade row")?, ID, "ws trade px")?;
            let quantity = value_f64(field(entry, "sz", ID, "ws trade row")?, ID, "ws trade sz")?;
            let side = value_str(
                field(entry, "side", ID, "ws trade row")?,
                ID,
                "ws trade side",
            )?;
            let side = parse_okx_side(side)?;
            let time = value_i64(field(entry, "ts", ID, "ws trade row")?, ID, "ws trade ts")?;
            trades.push(trade_from_values(
                ID,
                time,
                price,
                quantity,
                Some(side),
                Some(id.to_owned()),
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
                "requested {limit} trades but OKX trades returns at most {TRADE_PAGE_MAX} trades per request"
            )));
        }
        if end_time.is_some() {
            return Err(err(
                "OKX market trades returns only the newest trades and cannot page older history",
            ));
        }
        let url = format!(
            "{}/api/v5/market/trades?instType=SPOT&instId={}&limit={limit}",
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
        let _ = plan_trade_series(self, series)?;
        let value = parse_json_value(body, ID, "trades")?;
        let object = as_object(&value, ID, "trades")?;
        let code = value_str(field(object, "code", ID, "trades")?, ID, "trades code")?;
        if code != "0" {
            let message = object
                .get("msg")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(err(format!("OKX returned code {code}: {message}")));
        }
        let data = as_array(field(object, "data", ID, "trades")?, ID, "trades data")?;
        let mut trades = Vec::with_capacity(data.len());
        for row in data {
            let entry = as_object(row, ID, "trades row")?;
            let id = value_str(
                field(entry, "tradeId", ID, "trades row")?,
                ID,
                "trades tradeId",
            )?;
            let price = value_f64(field(entry, "px", ID, "trades row")?, ID, "trades px")?;
            let quantity = value_f64(field(entry, "sz", ID, "trades row")?, ID, "trades sz")?;
            let side = value_str(field(entry, "side", ID, "trades row")?, ID, "trades side")?;
            let side = parse_okx_side(side)?;
            let time = value_i64(field(entry, "ts", ID, "trades row")?, ID, "trades ts")?;
            trades.push(trade_from_values(
                ID,
                time,
                price,
                quantity,
                Some(side),
                Some(id.to_owned()),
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

fn parse_okx_side(text: &str) -> Result<TradeSide, AdapterError> {
    match text.to_ascii_lowercase().as_str() {
        "buy" => Ok(TradeSide::Buy),
        "sell" => Ok(TradeSide::Sell),
        other => Err(err(format!(
            "unexpected OKX trade side '{other}' (expected buy or sell)"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::MAX_HISTORY_BODY_BYTES;

    const T0: i64 = 1_767_225_600_000;
    const MINUTE: i64 = 60_000;
    const DAY: i64 = 86_400_000;

    fn adapter() -> OkxAdapter {
        OkxAdapter::new().expect("okx adapter")
    }

    fn key(timeframe: Timeframe) -> SeriesKey {
        SeriesKey::new("OKX", "BTC-USDT", timeframe).expect("series")
    }

    fn history_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/okx/history.json")
    }

    fn ws_kline_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/okx/ws_kline.json")
    }

    fn ws_trade_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/okx/ws_trade.json")
    }

    fn daily_history(days: usize, forming_last: bool) -> Vec<u8> {
        let mut rows = Vec::new();
        for day in (0..days).rev() {
            let time = T0 + day as i64 * DAY;
            let open = 100.0 + day as f64;
            let confirm = if day == days - 1 && forming_last {
                "0"
            } else {
                "1"
            };
            rows.push(serde_json::json!([
                time.to_string(),
                format!("{open}"),
                format!("{}", open + 2.0),
                format!("{}", open - 1.0),
                format!("{}", open + 0.5),
                "1.0",
                "1.0",
                "1.0",
                confirm
            ]));
        }
        serde_json::to_vec(&serde_json::json!({"code": "0", "msg": "", "data": rows}))
            .expect("json")
    }

    #[test]
    fn history_fixture_parses_closed_and_forming_rows() {
        let updates = adapter()
            .parse_history(&key(Timeframe::M1), history_fixture().as_bytes())
            .expect("parse");
        assert_eq!(updates.len(), 10);
        for (index, update) in updates.iter().take(9).enumerate() {
            match update {
                BarUpdate::Closed(series, bar) => {
                    assert_eq!(series.venue(), "OKX");
                    assert_eq!(series.symbol(), "BTC-USDT");
                    assert_eq!(bar.time(), T0 + index as i64 * MINUTE);
                    assert_eq!(bar.open(), 100.0 + index as f64);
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
    fn ws_kline_fixture_forms_and_confirm_changes_status() {
        let series = key(Timeframe::M1);
        let forming = adapter()
            .handle_ws_message(&series, ws_kline_fixture())
            .expect("ws");
        assert_eq!(forming.len(), 1);
        match &forming[0] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert_eq!(bar.close(), 109.75);
            }
            other => panic!("expected forming, got {other:?}"),
        }
        let closed_text = ws_kline_fixture().replace("\"0\"", "\"1\"");
        assert_ne!(closed_text, ws_kline_fixture());
        let closed = adapter()
            .handle_ws_message(&series, &closed_text)
            .expect("ws closed");
        assert!(matches!(&closed[0], BarUpdate::Closed(_, bar) if bar.time() == T0 + 9 * MINUTE));
    }

    #[test]
    fn ws_ack_pong_trade_and_errors() {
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
                .handle_ws_message(&series, "pong")
                .expect("pong")
                .is_empty()
        );
        assert!(adapter
            .handle_ws_message(
                &series,
                r#"{"event":"subscribe","arg":{"channel":"candle1m","instId":"BTC-USDT"},"connId":"x"}"#
            )
            .expect("ack")
            .is_empty());
        let error = adapter
            .handle_ws_message(
                &series,
                r#"{"event":"error","code":"60012","msg":"Invalid request"}"#,
            )
            .expect_err("error event");
        assert!(error.message().contains("60012"));
        assert!(adapter.keepalive_message().is_some());
    }

    #[test]
    fn weekly_history_aggregates_utc_daily_candles() {
        let updates = adapter()
            .parse_history(&key(Timeframe::W1), &daily_history(15, true))
            .expect("weekly");
        // 14 closed days make two complete weeks; the 15th day is forming and yields a
        // forming weekly bar for the new epoch-aligned week.
        assert_eq!(updates.len(), 3);
        match &updates[0] {
            BarUpdate::Closed(_, bar) => {
                assert_eq!(bar.time(), T0);
                assert_eq!(bar.open(), 100.0);
                assert_eq!(bar.close(), 106.5);
                assert_eq!(bar.volume(), 7.0);
            }
            other => panic!("expected closed week, got {other:?}"),
        }
        assert!(matches!(&updates[1], BarUpdate::Closed(_, bar) if bar.time() == T0 + 7 * DAY));
        match &updates[2] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), T0 + 14 * DAY);
                assert_eq!(bar.open(), 114.0);
                assert_eq!(bar.volume(), 1.0);
            }
            other => panic!("expected forming week, got {other:?}"),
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
            br#"{"code":"0"}"#,
            br#"{"code":"50011","msg":"Rate limit","data":[]}"#,
            br#"{"code":"0","data":[[1,2]]}"#,
            br#"{"code":"0","data":[["1767225600000","1","2","0.5","1","1","1","1","2"]]}"#,
            br#"{"code":"0","data":[["1767225600000","1","0.5","2","1","1","1","1","1"]]}"#,
            br#"{"code":"0","data":["bad"]}"#,
        ] {
            assert!(adapter.parse_history(&series, body).is_err(), "{body:?}");
        }
        let huge = vec![b' '; MAX_HISTORY_BODY_BYTES + 1];
        assert!(adapter.parse_history(&series, &huge).is_err());
        for message in [
            "",
            "not json",
            "{}",
            r#"{"arg":{"channel":"candle1m","instId":"BTC-USDT"}}"#,
            r#"{"arg":{"channel":"candle1m","instId":"BTC-USDT"},"data":[["1","1"]]}"#,
        ] {
            assert!(
                adapter.handle_ws_message(&series, message).is_err(),
                "{message}"
            );
        }
        let other_channel = r#"{"arg":{"channel":"candle5m","instId":"BTC-USDT"},"data":[["1767225600000","1","2","0.5","1","1","1","1","0"]]}"#;
        assert!(
            adapter
                .handle_ws_message(&series, other_channel)
                .expect("unrelated")
                .is_empty()
        );
    }

    #[test]
    fn symbol_mapping_and_requests() {
        let adapter = adapter();
        let btc = adapter.canonical_symbol("btcusdt").expect("default");
        assert_eq!(btc.symbol(), "BTC-USDT");
        assert_eq!(btc.venue(), "OKX");
        assert_eq!(btc.display_name(), "BTC/USDT");
        let generic = adapter.canonical_symbol("pepe/usdt").expect("generic");
        assert_eq!(generic.symbol(), "PEPE-USDT");
        assert_eq!(generic.venue_symbol(), "PEPE-USDT");
        assert!(adapter.canonical_symbol("BTCUSD").is_none());
        assert!(adapter.canonical_symbol("BTC-USD-X").is_none());

        let custom = OkxAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9")
            .expect("endpoints");
        let request = custom
            .history_request(&key(Timeframe::M1), 5, Some(123))
            .expect("request");
        assert_eq!(
            request.url().to_string(),
            "http://127.0.0.1:9/api/v5/market/history-candles?instId=BTC-USDT&bar=1m&limit=6&after=123"
        );
        let daily = custom
            .history_request(&key(Timeframe::D1), 2, None)
            .expect("daily");
        assert!(daily.url().to_string().contains("bar=1Dutc"));
        assert!(!daily.url().to_string().contains("after="));
        let weekly = custom
            .history_request(&key(Timeframe::W1), 2, None)
            .expect("weekly");
        assert!(weekly.url().to_string().contains("bar=1Dutc"));
        assert!(weekly.url().to_string().contains("limit=22"));
        assert!(
            custom
                .history_request(&key(Timeframe::M1), 301, None)
                .is_ok()
        );
        assert!(
            custom
                .history_request(&key(Timeframe::M1), 10_001, None)
                .is_err()
        );
        assert_eq!(custom.max_history_bars(Timeframe::W1), 1_428);

        let subscription = custom.live_subscription(&key(Timeframe::M1)).expect("ws");
        assert_eq!(
            subscription.ws_url.to_string(),
            "ws://127.0.0.1:9/ws/v5/business"
        );
        assert_eq!(
            subscription.subscribe_messages,
            vec![r#"{"op":"subscribe","args":[{"channel":"candle1m","instId":"BTC-USDT"}]}"#]
        );
        let weekly_sub = custom
            .live_subscription(&key(Timeframe::W1))
            .expect("ws w1");
        assert_eq!(
            weekly_sub.subscribe_messages,
            vec![r#"{"op":"subscribe","args":[{"channel":"candle1Dutc","instId":"BTC-USDT"}]}"#]
        );
        assert_eq!(subscription.keepalive_interval_ms, Some(25_000));
    }

    #[test]
    fn trade_feed_subscription_parsers_and_recent_only_request() {
        let adapter = OkxAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9")
            .expect("endpoints");
        let series = key(Timeframe::Ticks(10));
        adapter.validate_series(&series).expect("tick series");
        let sub = adapter.trade_subscription(&series).expect("trade sub");
        assert_eq!(sub.ws_url.to_string(), "ws://127.0.0.1:9/ws/v5/public");
        assert_eq!(
            sub.subscribe_messages,
            vec![r#"{"op":"subscribe","args":[{"channel":"trades","instId":"BTC-USDT"}]}"#]
        );
        let trades = adapter
            .parse_ws_trades(&series, ws_trade_fixture())
            .expect("ws trades");
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].time(), 1_767_226_170_000);
        assert_eq!(trades[0].price(), 109.5);
        assert_eq!(trades[0].quantity(), 0.1);
        assert_eq!(trades[0].side(), Some(TradeSide::Buy));
        assert_eq!(trades[0].id(), Some("1"));
        assert!(
            adapter
                .parse_ws_trades(&series, "pong")
                .expect("pong")
                .is_empty()
        );
        assert!(
            adapter
                .parse_ws_trades(
                    &series,
                    r#"{"event":"subscribe","arg":{"channel":"trades"}}"#
                )
                .expect("ack")
                .is_empty()
        );
        assert!(
            adapter
                .parse_ws_trades(&series, r#"{"event":"error","code":"60012","msg":"bad"}"#)
                .is_err()
        );
        let history = adapter
            .parse_trade_history(
                &series,
                include_str!("../../../fixtures/providers/okx/trade_history.json").as_bytes(),
            )
            .expect("trade history");
        assert_eq!(history.len(), 4);
        assert_eq!(history[0].id(), Some("4"));
        assert_eq!(history[0].side(), Some(TradeSide::Sell));
        assert_eq!(history[3].time(), 1_767_226_141_000);
        let request = adapter
            .trade_history_request(&series, 500, None)
            .expect("request");
        assert_eq!(
            request.url().to_string(),
            "http://127.0.0.1:9/api/v5/market/trades?instType=SPOT&instId=BTC-USDT&limit=500"
        );
        assert!(
            adapter
                .trade_history_request(&series, 500, Some(1))
                .is_err()
        );
        assert!(adapter.trade_history_request(&series, 501, None).is_err());
        assert_eq!(
            adapter.descriptor().trade_history(),
            TradeHistorySupport::Recent { max_trades: 500 }
        );
    }
}
