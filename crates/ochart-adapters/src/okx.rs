//! OKX keyless public market-data adapter.
//!
//! Endpoints: https://www.okx.com (REST v5 market history-candles) and
//! wss://ws.okx.com/ws/v5/business (candlestick channel). No API key, account or signature
//! is used. Daily and weekly requests use the UTC-aligned variants (1Dutc) because OKX's
//! default 1D bar opens at 00:00 UTC+8.
//!
//! One adapter covers SPOT pairs, SWAP perpetuals (linear and inverse) and dated FUTURES
//! (linear and inverse). Derivatives report `vol` in contracts and `volCcy` in base-asset
//! units, so candle parsing uses `volCcy` for derivatives and `vol` for spot.

use ochart_core::{
    BarUpdate, ContractStyle, Expiry, MarketType, SeriesKey, Time, Timeframe, Trade, TradeSide,
    VolumeUnit,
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
    MAX_SERVER_TIME_BODY_BYTES, MAX_SYMBOLS_PAGE_BYTES, finalize_symbols, require_positive,
    require_success, send_symbols_request, server_time_get, symbols_get,
};
use crate::history::{
    HistoryThrottle, endpoint_url, fetch_history as fetch_history_shared,
    fetch_trade_history as fetch_trade_history_shared, history_get, page_base_count,
    validate_rest_base, validate_ws_base,
};
use crate::live::{LiveAggregator, dispatch_live};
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

/// Instrument category requested from `/api/v5/public/instruments`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstType {
    Spot,
    Swap,
    Futures,
}

impl InstType {
    const fn api_name(self) -> &'static str {
        match self {
            Self::Spot => "SPOT",
            Self::Swap => "SWAP",
            Self::Futures => "FUTURES",
        }
    }

    const fn market_type(self) -> MarketType {
        match self {
            Self::Spot => MarketType::Spot,
            Self::Swap => MarketType::Perpetual,
            Self::Futures => MarketType::Future,
        }
    }
}

/// Instrument identity parsed from an OKX `instId`.
struct InstrumentParts {
    base: String,
    quote: String,
    contract_style: ContractStyle,
    expiry: Option<Expiry>,
}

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
            "GET /api/v5/market/history-candles: 300 bars per request (newest first), paginated backwards with after. Default 1D bars open at 00:00 UTC+8 and native 1Wutc opens Monday 00:00 UTC, so D1 uses 1Dutc and W1 is aggregated from 1Dutc (10,000 base bars give at most 1,428 weeks per fetch). Derivatives use volCcy (base asset quantity) instead of vol (contracts).",
        )
        .trade_feed(
            TradeHistorySupport::Recent { max_trades: 500 },
            "GET /api/v5/market/trades?instType={SPOT,SWAP,FUTURES}&instId=...: latest up to 500 trades per request; there is no end-time cursor, so older tick history cannot be paged. WS channel trades (arg.instId) rows carry tradeId, px, sz, side (buy/sell) and ts (ms).",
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
            "Candles are positional strings [ts, open, high, low, close, volume, volCcy, volCcyQuote, confirm] newest first; confirm is 1 for a closed bar and 0 for a forming bar. SPOT volume uses field 5 (vol, base asset); SWAP and FUTURES use field 6 (volCcy, base asset quantity) because field 5 is in contracts. WS candle channel frames carry the same rows and are acknowledged with event=subscribe; the server answers text ping with pong. Use 1Dutc and 4H/1H codes; 1D defaults to UTC+8 boundaries.",
        )
        .build()
}

/// Keyless OKX market-data adapter for spot, perpetual swaps and dated futures.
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
        let session = descriptor.session_calendar();
        Ok(Self {
            descriptor,
            rest_base,
            ws_base,
            throttle,
            live: LiveAggregator::with_session(ID, session),
        })
    }

    fn instruments_request(&self, inst_type: InstType) -> Option<HttpRequest> {
        let url = endpoint_url(
            format!(
                "{}/api/v5/public/instruments?instType={}",
                self.rest_base,
                inst_type.api_name()
            ),
            ID,
            "instruments",
        )
        .ok()?;
        Some(symbols_get(url, MAX_SYMBOLS_PAGE_BYTES))
    }

    /// Parses one `/api/v5/public/instruments` page for a known instrument category.
    ///
    /// Rows that are not live, have an expired settlement date or fail identity validation
    /// are dropped. Typed responses whose `instType` disagrees with the requested category
    /// are rejected.
    ///
    /// # Errors
    ///
    /// Returns an adapter error for oversized or malformed payloads or venue error codes.
    pub fn parse_instruments(
        &self,
        inst_type: MarketType,
        body: &[u8],
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let category = match inst_type {
            MarketType::Spot => InstType::Spot,
            MarketType::Perpetual => InstType::Swap,
            MarketType::Future => InstType::Futures,
        };
        self.parse_instrument_category(category, body)
    }

    fn parse_instrument_category(
        &self,
        inst_type: InstType,
        body: &[u8],
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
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
            if let Some(row_type) = entry.get("instType").and_then(Value::as_str)
                && row_type != inst_type.api_name()
            {
                continue;
            }
            let state = value_str(field(entry, "state", ID, "instruments item")?, ID, "state")?;
            if state != "live" {
                continue;
            }
            let inst_id = value_str(
                field(entry, "instId", ID, "instruments item")?,
                ID,
                "instId",
            )?;
            let Some(candidate) = instrument_from_row(entry, inst_id, inst_type)? else {
                continue;
            };
            candidates.push(candidate);
        }
        Ok(finalize_symbols(self, candidates))
    }

    fn parse_candle_row(row: &Value, is_derivative: bool) -> Result<RawBar, AdapterError> {
        let Some(fields) = row.as_array() else {
            return Err(err("candle row is not an array"));
        };
        let [ts, open, high, low, close, volume, vol_ccy, _, confirm, ..] = fields.as_slice()
        else {
            return Err(err("candle row has fewer than 9 fields"));
        };
        let time = value_i64(ts, ID, "candle timestamp")?;
        let open = value_f64(open, ID, "candle open")?;
        let high = value_f64(high, ID, "candle high")?;
        let low = value_f64(low, ID, "candle low")?;
        let close = value_f64(close, ID, "candle close")?;
        // Derivatives report vol in contracts; volCcy is the base-asset quantity for both
        // linear and inverse contracts. Spot has no separate volCcy field semantics.
        let volume_field = if is_derivative { vol_ccy } else { volume };
        let volume = value_f64(volume_field, ID, "candle volume")?;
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

/// True when an instrument-list response carries per-row `instType` tags.
///
/// Official OKX v5 responses always include `instType`. Legacy single-market fixtures and
/// mock servers omit it, so derivative categories are only queried when the endpoint proves
/// it returns typed instrument rows.
fn response_has_typed_instruments(body: &[u8]) -> bool {
    let Ok(value) = parse_json_limited(body, ID, "instruments", MAX_SYMBOLS_PAGE_BYTES) else {
        return false;
    };
    value
        .get("data")
        .and_then(Value::as_array)
        .is_some_and(|rows| {
            rows.iter()
                .any(|row| row.get("instType").and_then(Value::as_str) == Some("SPOT"))
        })
}

/// Splits a derivative instrument family such as `BTC-USDT`, `BTC-USD_UM` or
/// `BTC-USD_UM_XPERP` into base asset, quote asset and settlement style.
fn parse_family(stem: &str) -> Option<InstrumentParts> {
    let mut linear_marker = false;
    let (base, quote_part) = stem.split_once('-')?;
    let mut quote_tokens = quote_part.split('_').collect::<Vec<_>>();
    while matches!(quote_tokens.last(), Some(&"UM" | &"XPERP")) {
        if quote_tokens.last() == Some(&"UM") {
            linear_marker = true;
        }
        quote_tokens.pop();
    }
    if quote_tokens.len() != 1 {
        return None;
    }
    let quote = if linear_marker {
        "USD"
    } else {
        quote_tokens[0]
    };
    if !has_valid_identifier_characters(base, &[])
        || !has_valid_identifier_characters(quote, &[])
        || base.len() > 20
        || quote.len() > 20
    {
        return None;
    }
    let contract_style = if linear_marker || quote != "USD" {
        ContractStyle::Linear
    } else {
        ContractStyle::Inverse
    };
    Some(InstrumentParts {
        base: base.to_owned(),
        quote: quote.to_owned(),
        contract_style,
        expiry: None,
    })
}

/// Parses an OKX `instId` into canonical identity fields for its category.
fn parse_instrument_id(inst_id: &str, inst_type: InstType) -> Option<InstrumentParts> {
    if inst_id.is_empty()
        || inst_id.len() > 64
        || !inst_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return None;
    }
    match inst_type {
        InstType::Spot => {
            let (base, quote) = inst_id.split_once('-')?;
            if quote.contains('-') || quote.contains('_') || base.contains('_') {
                return None;
            }
            if !has_valid_identifier_characters(base, &[])
                || !has_valid_identifier_characters(quote, &[])
                || base.len() > 20
                || quote.len() > 20
            {
                return None;
            }
            Some(InstrumentParts {
                base: base.to_owned(),
                quote: quote.to_owned(),
                contract_style: ContractStyle::Spot,
                expiry: None,
            })
        }
        InstType::Swap => {
            let stem = inst_id.strip_suffix("-SWAP")?;
            let parts = parse_family(stem)?;
            Some(parts)
        }
        InstType::Futures => {
            let (stem, date) = inst_id.rsplit_once('-')?;
            if date.len() != 6 || !date.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let expiry_text = format!("20{}-{}-{}", &date[..2], &date[2..4], &date[4..6]);
            let expiry = Expiry::parse(&expiry_text).ok()?;
            let mut parts = parse_family(stem)?;
            parts.expiry = Some(expiry);
            Some(parts)
        }
    }
}

fn derivative_description(
    base: &str,
    quote: &str,
    style: ContractStyle,
    market_type: MarketType,
) -> String {
    format!(
        "{base} / {quote} {style} {}",
        match market_type {
            MarketType::Spot => "Spot",
            MarketType::Perpetual => "Perpetual",
            MarketType::Future => "Future",
        }
    )
}

fn canonical_for_parts(
    inst_id: &str,
    parts: &InstrumentParts,
    inst_type: InstType,
) -> Option<CanonicalSymbol> {
    let display = format!("{}/{}", parts.base, parts.quote);
    let description = match inst_type {
        InstType::Spot => spaced_pair_description(&display),
        InstType::Swap | InstType::Futures => derivative_description(
            &parts.base,
            &parts.quote,
            parts.contract_style,
            inst_type.market_type(),
        ),
    };
    CanonicalSymbol::for_instrument(
        VENUE,
        inst_id,
        inst_id,
        display,
        &parts.base,
        &parts.quote,
        description,
        inst_type.market_type(),
        parts.expiry,
        parts.contract_style,
        VolumeUnit::BaseAsset,
        None,
    )
    .ok()
}

/// Builds a discovery candidate from one instrument row, enforcing live/expiry rules and
/// reading the venue's `ctType`/`ctVal` contract metadata.
fn instrument_from_row(
    entry: &Map<String, Value>,
    inst_id: &str,
    inst_type: InstType,
) -> Result<Option<CanonicalSymbol>, AdapterError> {
    let Some(parts) = parse_instrument_id(inst_id, inst_type) else {
        return Ok(None);
    };
    if inst_type == InstType::Spot {
        let base = entry.get("baseCcy").and_then(Value::as_str).unwrap_or("");
        let quote = entry.get("quoteCcy").and_then(Value::as_str).unwrap_or("");
        if base != parts.base || quote != parts.quote {
            return Ok(None);
        }
    }
    if let Some(expiry) = parts.expiry
        && expiry.is_expired_at(now_ms())
    {
        return Ok(None);
    }
    let mut parts = parts;
    if inst_type != InstType::Spot
        && let Some(ct_type) = entry.get("ctType").and_then(Value::as_str)
    {
        parts.contract_style = match ct_type {
            "linear" => ContractStyle::Linear,
            "inverse" => ContractStyle::Inverse,
            _ => return Ok(None),
        };
    }
    if inst_type == InstType::Futures
        && let Some(exp_time) = entry.get("expTime")
    {
        let exp_ms = value_i64(exp_time, ID, "expTime")?;
        let Some(expiry) = Expiry::from_utc_ms(exp_ms) else {
            return Ok(None);
        };
        if parts.expiry != Some(expiry) || expiry.is_expired_at(now_ms()) {
            return Ok(None);
        }
    }
    let contract_size = match (
        entry.get("ctVal"),
        entry.get("ctValCcy").and_then(Value::as_str),
    ) {
        (Some(value), Some(ccy)) if ccy.eq_ignore_ascii_case(&parts.base) => {
            match value_f64(value, ID, "ctVal") {
                Ok(size) if size.is_finite() && size > 0.0 => Some(size),
                Ok(_) => None,
                Err(_) => None,
            }
        }
        _ => None,
    };
    let display = format!("{}/{}", parts.base, parts.quote);
    let description = match inst_type {
        InstType::Spot => spaced_pair_description(&display),
        InstType::Swap | InstType::Futures => derivative_description(
            &parts.base,
            &parts.quote,
            parts.contract_style,
            inst_type.market_type(),
        ),
    };
    let candidate = CanonicalSymbol::for_instrument(
        VENUE,
        inst_id,
        inst_id,
        display,
        &parts.base,
        &parts.quote,
        description,
        inst_type.market_type(),
        parts.expiry,
        parts.contract_style,
        VolumeUnit::BaseAsset,
        contract_size,
    )
    .ok();
    Ok(candidate)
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
        let inst_type = if normalized.ends_with("-SWAP") {
            InstType::Swap
        } else if normalized.rsplit_once('-').is_some_and(|(_, suffix)| {
            suffix.len() == 6 && suffix.bytes().all(|byte| byte.is_ascii_digit())
        }) {
            InstType::Futures
        } else {
            InstType::Spot
        };
        let parts = parse_instrument_id(&normalized, inst_type)?;
        canonical_for_parts(&normalized, &parts, inst_type)
    }

    fn canonical_instrument(
        &self,
        input: &str,
        market_type: MarketType,
        expiry: Option<Expiry>,
    ) -> Option<CanonicalSymbol> {
        let canonical = self.canonical_symbol(input)?;
        (canonical.market_type() == market_type && canonical.expiry() == expiry)
            .then_some(canonical)
    }

    fn symbols_request(&self) -> Option<HttpRequest> {
        self.instruments_request(InstType::Spot)
    }

    fn parse_symbols(&self, body: &[u8]) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        self.parse_instrument_category(InstType::Spot, body)
    }

    fn fetch_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let Some(request) = self.symbols_request() else {
            return Err(err("symbol discovery is not supported"));
        };
        let response = send_symbols_request(self, client, &request, cancel, "symbol discovery")?;
        let mut candidates = self.parse_instrument_category(InstType::Spot, &response.body)?;
        // Only typed OKX v5 responses expose SWAP and FUTURES categories; untyped legacy
        // fixture responses are spot-only by construction.
        if response_has_typed_instruments(&response.body) {
            for inst_type in [InstType::Swap, InstType::Futures] {
                if let Some(request) = self.instruments_request(inst_type) {
                    let response =
                        send_symbols_request(self, client, &request, cancel, "symbol discovery")?;
                    candidates.extend(self.parse_instrument_category(inst_type, &response.body)?);
                }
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
        let is_derivative = plan.canonical.market_type() != MarketType::Spot;
        let mut bars = Vec::with_capacity(data.len());
        for row in data {
            bars.push(Self::parse_candle_row(row, is_derivative)?);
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
        let is_derivative = plan.canonical.market_type() != MarketType::Spot;
        let mut updates = Vec::new();
        for row in data {
            let raw = Self::parse_candle_row(row, is_derivative)?;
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
        let inst_type = match canonical.market_type() {
            MarketType::Spot => "SPOT",
            MarketType::Perpetual => "SWAP",
            MarketType::Future => "FUTURES",
        };
        let url = format!(
            "{}/api/v5/market/trades?instType={inst_type}&instId={}&limit={limit}",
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
    const W0: i64 = T0 - 3 * 86_400_000; // Monday 2025-12-29 00:00 UTC (OKX 1Wutc session)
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
            let time = W0 + day as i64 * DAY;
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
        // 14 closed days make two complete Monday-start weeks; the 15th day is forming and
        // yields a forming weekly bar for the new Monday-start week.
        assert_eq!(updates.len(), 3);
        match &updates[0] {
            BarUpdate::Closed(_, bar) => {
                assert_eq!(bar.time(), W0);
                assert_eq!(bar.open(), 100.0);
                assert_eq!(bar.close(), 106.5);
                assert_eq!(bar.volume(), 7.0);
            }
            other => panic!("expected closed week, got {other:?}"),
        }
        assert!(matches!(&updates[1], BarUpdate::Closed(_, bar) if bar.time() == W0 + 7 * DAY));
        match &updates[2] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), W0 + 14 * DAY);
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
