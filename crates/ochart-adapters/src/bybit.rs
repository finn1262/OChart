//! Bybit keyless public spot, linear and inverse market-data adapter.
//!
//! Endpoints: https://api.bybit.com (REST v5) and
//! wss://stream.bybit.com/v5/public/{spot,linear,inverse} (public WebSocket). No API key,
//! account or signature is used. A single [BybitAdapter] serves spot pairs, linear and inverse
//! perpetuals, and linear and inverse dated futures with full instrument identity.
//!
//! Volume units: For spot and linear candles the REST `volume` field and WS `volume` field are
//! already base-asset quantities. For inverse candles Bybit reports `volume` in quote coin (USD)
//! and `turnover` in base coin, so This adapter intentionally reads `turnover` for inverse
//! REST/WS candles and labels every instrument `VolumeUnit::BaseAsset`.
//!
//! Discovery paginates `/v5/market/instruments-info` for all configured categories and drops
//! non-Trading and expired dated contracts. Dated futures are rejected explicitly for live
//! subscriptions once their UTC expiry day has passed.

use std::collections::BTreeSet;

use ochart_core::{
    BarUpdate, ContractStyle, Expiry, MarketType, SeriesKey, Time, Timeframe, Trade, TradeSide,
    VolumeUnit,
};
use ochart_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, Url};
use ochart_sdk::AdapterError;
use serde_json::Value;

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
use crate::live::{LiveAggregator, dispatch_live};
use crate::parse::{
    BarStatus, RawBar, as_array, as_object, field, now_ms, parse_json_limited, parse_json_text,
    parse_json_value, raw_bar_from_fields, trade_from_values, updates_from_base_for_with_session,
    value_bool, value_f64, value_i64, value_str,
};
use crate::subscription::LiveSubscription;
use crate::symbol::{
    CanonicalSymbol, default_symbols_from_table, find_default_symbol,
    has_valid_identifier_characters, split_quote_suffix,
};

const ID: &str = "bybit";
const VENUE: &str = "BYBIT";
const REST_BASE: &str = "https://api.bybit.com";
const WS_BASE: &str = "wss://stream.bybit.com";
const PAGE_MAX: usize = 1_000;
const BASE_BAR_BUDGET: usize = 10_000;
const KEEPALIVE_MS: u64 = 20_000;
const KEEPALIVE_TEXT: &str = "{\"op\":\"ping\"}";
/// Every quote asset on Bybit's spot instruments; longest-suffix matching resolves
/// overlapping quotes (USD/USD1/USDC/USDE/USDG).
const QUOTE_ASSETS: &[&str] = &[
    "USDT", "USDC", "USD", "BTC", "ETH", "EUR", "DAI", "BRZ", "TRY", "AED", "PLN", "RLUSD", "SOL",
    "USD1", "USDE", "USDG", "XUSD",
];

/// Bybit market category served by `/v5/market/instruments-info`,
/// `/v5/market/kline`, `/v5/market/recent-trade` and `/v5/public/<category>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BybitCategory {
    /// Spot pairs.
    Spot,
    /// USDT/USDC-margined linear contracts.
    Linear,
    /// USD-margined inverse contracts.
    Inverse,
}

impl BybitCategory {
    /// Bybit's lowercase category path segment.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Spot => "spot",
            Self::Linear => "linear",
            Self::Inverse => "inverse",
        }
    }

    /// Public WebSocket endpoint path for this category.
    pub const fn ws_path(self) -> &'static str {
        match self {
            Self::Spot => "/v5/public/spot",
            Self::Linear => "/v5/public/linear",
            Self::Inverse => "/v5/public/inverse",
        }
    }

    fn from_str(text: &str) -> Option<Self> {
        match text {
            "spot" => Some(Self::Spot),
            "linear" => Some(Self::Linear),
            "inverse" => Some(Self::Inverse),
            _ => None,
        }
    }
}

const DEFAULT_SYMBOLS: &[(&str, &str, &str, &str, &str)] = &[
    ("BTCUSDT", "BTCUSDT", "BTC/USDT", "BTC", "USDT"),
    ("ETHUSDT", "ETHUSDT", "ETH/USDT", "ETH", "USDT"),
    ("SOLUSDT", "SOLUSDT", "SOL/USDT", "SOL", "USDT"),
    ("XRPUSDT", "XRPUSDT", "XRP/USDT", "XRP", "USDT"),
    ("DOGEUSDT", "DOGEUSDT", "DOGE/USDT", "DOGE", "USDT"),
    ("ADAUSDT", "ADAUSDT", "ADA/USDT", "ADA", "USDT"),
    ("AVAXUSDT", "AVAXUSDT", "AVAX/USDT", "AVAX", "USDT"),
    ("LINKUSDT", "LINKUSDT", "LINK/USDT", "LINK", "USDT"),
];

fn err(message: impl AsRef<str>) -> AdapterError {
    crate::parse::adapter_error(ID, message)
}

fn descriptor_builder() -> VenueDescriptorBuilder {
    VenueDescriptor::builder(ID, VENUE, "Bybit", AssetClass::Crypto)
}

fn build_descriptor() -> Result<VenueDescriptor, AdapterError> {
    let rate = RateLimitSpec::new(
        "history",
        600,
        5_000,
        600.0,
        4.0,
        8.0,
        "Bybit keyless limit: 600 requests per 5 s per IP. OChart self-imposes 4 req/s with burst 8.",
    )?;
    descriptor_builder()
        .interval(Timeframe::M1, "1", IntervalMode::Native)
        .interval(Timeframe::M5, "5", IntervalMode::Native)
        .interval(Timeframe::M15, "15", IntervalMode::Native)
        .interval(Timeframe::M30, "30", IntervalMode::Native)
        .interval(Timeframe::H1, "60", IntervalMode::Native)
        .interval(Timeframe::H4, "240", IntervalMode::Native)
        .interval(Timeframe::D1, "D", IntervalMode::Native)
        .interval(
            Timeframe::W1,
            "D",
            IntervalMode::Derived {
                base: Timeframe::D1,
            },
        )
        .history_note(
            "GET /v5/market/kline?category={spot,linear,inverse}: 1,000 bars per request (newest first), paged backwards with end. Linear and spot volume (index 5) is base asset; inverse volume (index 5) is quote coin (USD) so index 6 turnover (base coin) is used for inverse bars. Bybit native W candles open Monday 00:00 UTC and are not aligned with OChart epoch-aligned weekly buckets, so W1 is aggregated from native D candles (10,000 base bars give at most 1,428 weeks per fetch).",
        )
        .trade_feed(
            TradeHistorySupport::Recent { max_trades: 1_000 },
            "GET /v5/market/recent-trade?category={spot,linear,inverse}: newest up to 1,000 trades per request; there is no end-time cursor, so older tick history cannot be paged. WS publicTrade.<SYMBOL> topic carries T (trade time ms), S (Buy/Sell), v (quantity), p (price) and i (trade id). Note: derivative trade size is reported in contracts; OChart passes it through without conversion.",
        )
        .rate_limit(rate)
        .terms_class(
            "Bybit API Terms: own-use licence, no commercial exploitation of the API (6.9), no rights over content; no explicit redistribution clause found - unverified for public display. Keyless local instance only.",
        )
        .attribution_text(
            "Bybit public market data via api.bybit.com and stream.bybit.com. Bybit API Terms apply; not affiliated with or endorsed by Bybit.",
        )
        .docs_url("https://bybit-exchange.github.io/docs/v5/market/kline")
        .payload_notes(
            "REST response list rows are [start, open, high, low, close, volume, turnover] newest first; retCode must be 0. For inverse contracts turnover is base-coin volume and volume is USD quote, so turnover is used. WS kline messages use topic kline.<interval>.<symbol> with data[].confirm (true = closed, false = forming) and data[].turnover; inverse WS candles also use turnover as base volume. The REST kline has no closed flag; fetch_history derives forming from the cutoff. Spot, linear and inverse categories are supported; dated futures are rejected for live subscription after their UTC expiry.",
        )
        .build()
}

/// Parses Bybit's `DDMMMYY` dated-futures suffix (for example `27MAR26`).
fn parse_delivery_suffix(text: &str) -> Option<Expiry> {
    let bytes = text.as_bytes();
    if bytes.len() != 7
        || !bytes[0..2].iter().all(u8::is_ascii_digit)
        || !bytes[5..7].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let month = match &text[2..5] {
        "JAN" => 1,
        "FEB" => 2,
        "MAR" => 3,
        "APR" => 4,
        "MAY" => 5,
        "JUN" => 6,
        "JUL" => 7,
        "AUG" => 8,
        "SEP" => 9,
        "OCT" => 10,
        "NOV" => 11,
        "DEC" => 12,
        _ => return None,
    };
    let day: u32 = text[0..2].parse().ok()?;
    let year: u32 = 2000 + text[5..7].parse::<u32>().ok()?;
    Expiry::parse(&format!("{year:04}-{month:02}-{day:02}")).ok()
}

/// Splits a dated ticker such as `BTCUSDT-27MAR26` into its undated prefix and UTC expiry.
fn split_dated_ticker(ticker: &str) -> Option<(&str, Expiry)> {
    let (prefix, suffix) = ticker.rsplit_once('-')?;
    if prefix.is_empty() || !has_valid_identifier_characters(prefix, &[]) {
        return None;
    }
    Some((prefix, parse_delivery_suffix(suffix)?))
}

/// Derives the display label, description, base, quote and settlement style for a Bybit
/// derivative ticker. The same derivation is used by discovery and `canonical_instrument`
/// so full identities round-trip through `finalize_symbols`.
fn derivative_identity(
    ticker: &str,
    market_type: MarketType,
    expiry: Option<Expiry>,
) -> Option<(String, String, String, String, ContractStyle)> {
    if !has_valid_identifier_characters(ticker, &['-']) {
        return None;
    }
    let (undated, suffix_expiry) = match market_type {
        MarketType::Spot => return None,
        MarketType::Perpetual => {
            if expiry.is_some() || ticker.contains('-') {
                return None;
            }
            (ticker, None)
        }
        MarketType::Future => {
            let (prefix, suffix) = split_dated_ticker(ticker)?;
            if Some(suffix) != expiry {
                return None;
            }
            (prefix, expiry)
        }
    };
    let (base, quote) = split_quote_suffix(undated, QUOTE_ASSETS)?;
    if base.is_empty() || quote.is_empty() {
        return None;
    }
    // Bybit linear contracts settle in USDT/USDC; inverse contracts are USD-quoted.
    let style = if quote == "USD" {
        ContractStyle::Inverse
    } else {
        ContractStyle::Linear
    };
    let display = match suffix_expiry {
        Some(date) => format!("{base}/{quote} {date}"),
        None => format!("{base}/{quote} Perp"),
    };
    let market_label = match market_type {
        MarketType::Perpetual => "Perpetual",
        MarketType::Future => "Future",
        MarketType::Spot => return None,
    };
    let expiry_label = suffix_expiry.map_or_else(String::new, |date| format!(" {date}"));
    let description = format!(
        "{base} / {quote} {} {market_label}{expiry_label}",
        style.label()
    );
    Some((display, description, base, quote, style))
}

/// Resolves the market type, expiry and settlement style declared by an instruments-info row.
fn contract_identity(
    category: BybitCategory,
    contract_type: Option<&str>,
    symbol: &str,
    delivery_time: Option<&Value>,
) -> Option<(MarketType, Option<Expiry>, ContractStyle)> {
    if category == BybitCategory::Spot {
        return contract_type
            .is_none()
            .then_some((MarketType::Spot, None, ContractStyle::Spot));
    }
    let style = match category {
        BybitCategory::Linear => ContractStyle::Linear,
        BybitCategory::Inverse => ContractStyle::Inverse,
        BybitCategory::Spot => return None,
    };
    match (category, contract_type?) {
        (BybitCategory::Linear, "LinearPerpetual")
        | (BybitCategory::Inverse, "InversePerpetual") => {
            Some((MarketType::Perpetual, None, style))
        }
        (BybitCategory::Linear, "LinearFutures") | (BybitCategory::Inverse, "InverseFutures") => {
            let suffix_expiry = split_dated_ticker(symbol).map(|(_, expiry)| expiry);
            let delivery_expiry = delivery_time
                .filter(|value| !value.is_null())
                .and_then(|value| value_i64(value, ID, "instruments-info deliveryTime").ok())
                .filter(|ms| *ms > 0)
                .and_then(Expiry::from_utc_ms);
            let expiry = match (suffix_expiry, delivery_expiry) {
                (Some(a), Some(b)) if a != b => return None,
                (Some(a), _) => Some(a),
                (_, Some(b)) => Some(b),
                (None, None) => return None,
            };
            Some((MarketType::Future, expiry, style))
        }
        _ => None,
    }
}

/// Keyless Bybit spot, linear and inverse market-data adapter.
pub struct BybitAdapter {
    descriptor: VenueDescriptor,
    rest_base: String,
    ws_base: String,
    categories: Vec<BybitCategory>,
    throttle: HistoryThrottle,
    live: LiveAggregator,
}

impl BybitAdapter {
    /// Creates the adapter with Bybit's production keyless endpoints and all three market
    /// categories (spot, linear, inverse).
    ///
    /// # Errors
    ///
    /// Returns an adapter error when built-in descriptor metadata fails validation.
    pub fn new() -> Result<Self, AdapterError> {
        Self::with_categories(REST_BASE, WS_BASE, &["spot", "linear", "inverse"])
    }

    /// Creates a spot-only adapter against custom REST and WebSocket base URLs.
    ///
    /// Retained for local spot fixtures and diagnostics that serve only
    /// `category=spot`; use [BybitAdapter::with_categories] to exercise all Bybit markets
    /// against a mock server, and [BybitAdapter::new] for production.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when a base URL is invalid or uses the wrong scheme.
    pub fn with_endpoints(rest_base: &str, ws_base: &str) -> Result<Self, AdapterError> {
        Self::with_categories(rest_base, ws_base, &["spot"])
    }

    /// Creates an adapter against custom base URLs with an explicit set of discovery categories.
    ///
    /// Accepted category names are `"spot"`, `"linear"` and `"inverse"`. Categories are
    /// de-duplicated in discovery order. At least one category is required.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when a base URL is invalid, uses the wrong scheme, a category
    /// name is unknown, or no categories are supplied.
    pub fn with_categories(
        rest_base: &str,
        ws_base: &str,
        categories: &[&str],
    ) -> Result<Self, AdapterError> {
        if categories.is_empty() {
            return Err(err("at least one Bybit market category is required"));
        }
        let descriptor = build_descriptor()?;
        let rest_base = validate_rest_base(rest_base, ID)?;
        let ws_base = validate_ws_base(ws_base, ID)?;
        let throttle = HistoryThrottle::new(ID, descriptor.primary_rate_limit()?)?;
        let mut unique: Vec<BybitCategory> = Vec::with_capacity(categories.len());
        for name in categories {
            let category = BybitCategory::from_str(name)
                .ok_or_else(|| err(format!("unknown Bybit market category '{name}'")))?;
            if !unique.contains(&category) {
                unique.push(category);
            }
        }
        let session = descriptor.session_calendar();
        Ok(Self {
            descriptor,
            rest_base,
            ws_base,
            categories: unique,
            throttle,
            live: LiveAggregator::with_session(ID, session),
        })
    }

    fn check_envelope(object: &serde_json::Map<String, Value>) -> Result<(), AdapterError> {
        if let Some(success) = object.get("success").and_then(Value::as_bool)
            && !success
        {
            let detail = object
                .get("ret_msg")
                .and_then(Value::as_str)
                .unwrap_or("request failed");
            return Err(err(format!("Bybit rejected the request: {detail}")));
        }
        Ok(())
    }

    /// Selects the base-asset volume field for one REST kline row.
    ///
    /// Inverse candles report `volume` in USD and `turnover` in base coin; spot and linear
    /// report base coin in `volume`.
    fn parse_history_row(row: &Value, category: BybitCategory) -> Result<RawBar, AdapterError> {
        let Some(fields) = row.as_array() else {
            return Err(err("kline row is not an array"));
        };
        let minimum = if category == BybitCategory::Inverse {
            7
        } else {
            6
        };
        if fields.len() < minimum {
            return Err(err(format!(
                "kline row has fewer than {minimum} fields for {} category",
                category.as_str()
            )));
        }
        let time = value_i64(&fields[0], ID, "kline start")?;
        let open = value_f64(&fields[1], ID, "kline open")?;
        let high = value_f64(&fields[2], ID, "kline high")?;
        let low = value_f64(&fields[3], ID, "kline low")?;
        let close = value_f64(&fields[4], ID, "kline close")?;
        let volume = if category == BybitCategory::Inverse {
            value_f64(&fields[6], ID, "kline turnover")?
        } else {
            value_f64(&fields[5], ID, "kline volume")?
        };
        raw_bar_from_fields(
            time,
            [open, high, low, close, volume],
            BarStatus::Closed,
            ID,
            "kline",
        )
    }

    /// Selects the base-asset volume field for one WS kline candle.
    ///
    /// Inverse WS candles report `volume` in USD and `turnover` in base coin, so `turnover`
    /// is required for inverse; spot and linear use `volume`.
    fn parse_ws_candle(item: &Value, category: BybitCategory) -> Result<RawBar, AdapterError> {
        let object = as_object(item, ID, "ws kline data")?;
        let time = value_i64(
            field(object, "start", ID, "ws kline data")?,
            ID,
            "ws kline start",
        )?;
        let open = value_f64(
            field(object, "open", ID, "ws kline data")?,
            ID,
            "ws kline open",
        )?;
        let high = value_f64(
            field(object, "high", ID, "ws kline data")?,
            ID,
            "ws kline high",
        )?;
        let low = value_f64(
            field(object, "low", ID, "ws kline data")?,
            ID,
            "ws kline low",
        )?;
        let close = value_f64(
            field(object, "close", ID, "ws kline data")?,
            ID,
            "ws kline close",
        )?;
        let volume_name = if category == BybitCategory::Inverse {
            "turnover"
        } else {
            "volume"
        };
        let volume = value_f64(
            field(object, volume_name, ID, "ws kline data")?,
            ID,
            "ws kline volume field",
        )?;
        let confirm = value_bool(
            field(object, "confirm", ID, "ws kline data")?,
            ID,
            "ws kline confirm",
        )?;
        let status = if confirm {
            BarStatus::Closed
        } else {
            BarStatus::Forming
        };
        raw_bar_from_fields(
            time,
            [open, high, low, close, volume],
            status,
            ID,
            "ws kline",
        )
    }

    fn category_for(&self, canonical: &CanonicalSymbol) -> Result<BybitCategory, AdapterError> {
        let category = match (canonical.market_type(), canonical.contract_style()) {
            (MarketType::Spot, _) => BybitCategory::Spot,
            (MarketType::Perpetual | MarketType::Future, ContractStyle::Linear) => {
                BybitCategory::Linear
            }
            (MarketType::Perpetual | MarketType::Future, ContractStyle::Inverse) => {
                BybitCategory::Inverse
            }
            (other, style) => {
                return Err(err(format!(
                    "unsupported Bybit market identity ({other}, {style}) for {}",
                    canonical.symbol()
                )));
            }
        };
        if !self.categories.contains(&category) {
            return Err(err(format!(
                "Bybit {} category is not enabled on this adapter instance for {}",
                category.as_str(),
                canonical.symbol()
            )));
        }
        Ok(category)
    }

    fn parse_symbols_page(
        &self,
        body: &[u8],
        category: BybitCategory,
    ) -> Result<(Vec<CanonicalSymbol>, Option<String>), AdapterError> {
        let value = parse_json_limited(body, ID, "instruments-info", MAX_SYMBOLS_PAGE_BYTES)?;
        let object = as_object(&value, ID, "instruments-info")?;
        let code = value_i64(
            field(object, "retCode", ID, "instruments-info")?,
            ID,
            "instruments-info retCode",
        )?;
        if code != 0 {
            let message = object
                .get("retMsg")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(err(format!("Bybit returned retCode {code}: {message}")));
        }
        let result = as_object(
            field(object, "result", ID, "instruments-info")?,
            ID,
            "instruments-info result",
        )?;
        if let Some(reported) = result.get("category").and_then(Value::as_str)
            && BybitCategory::from_str(reported) != Some(category)
        {
            return Err(err(format!(
                "instruments-info returned category '{reported}' when '{category:?}' was requested"
            )));
        }
        let list = as_array(
            field(result, "list", ID, "instruments-info result")?,
            ID,
            "instruments-info list",
        )?;
        let now = now_ms();
        let mut candidates = Vec::new();
        for row in list {
            let entry = as_object(row, ID, "instruments-info item")?;
            let status = value_str(
                field(entry, "status", ID, "instruments-info item")?,
                ID,
                "status",
            )?;
            if status != "Trading" {
                continue;
            }
            let symbol = value_str(
                field(entry, "symbol", ID, "instruments-info item")?,
                ID,
                "symbol",
            )?;
            let base = value_str(
                field(entry, "baseCoin", ID, "instruments-info item")?,
                ID,
                "baseCoin",
            )?;
            let quote = value_str(
                field(entry, "quoteCoin", ID, "instruments-info item")?,
                ID,
                "quoteCoin",
            )?;
            let contract_type = entry.get("contractType").and_then(Value::as_str);
            let candidate = if category == BybitCategory::Spot {
                if !QUOTE_ASSETS.contains(&quote) {
                    continue;
                }
                let display = format!("{base}/{quote}");
                CanonicalSymbol::new(VENUE, symbol, symbol, display, base, quote).ok()
            } else {
                let Some((market_type, expiry, style)) =
                    contract_identity(category, contract_type, symbol, entry.get("deliveryTime"))
                else {
                    continue;
                };
                if expiry.is_some_and(|date| date.is_expired_at(now)) {
                    continue;
                }
                let ticker = symbol.to_ascii_uppercase();
                let Some((display, description, derived_base, derived_quote, derived_style)) =
                    derivative_identity(&ticker, market_type, expiry)
                else {
                    continue;
                };
                if derived_style != style
                    || derived_base != base.to_ascii_uppercase()
                    || derived_quote != quote.to_ascii_uppercase()
                {
                    continue;
                }
                let contract_size = entry
                    .get("contractSize")
                    .and_then(|value| value_f64(value, ID, "instruments-info contractSize").ok())
                    .filter(|size| size.is_finite() && *size > 0.0);
                CanonicalSymbol::for_instrument(
                    VENUE,
                    ticker.clone(),
                    symbol,
                    display,
                    derived_base,
                    derived_quote,
                    description,
                    market_type,
                    expiry,
                    style,
                    VolumeUnit::BaseAsset,
                    contract_size,
                )
                .ok()
            };
            if let Some(candidate) = candidate {
                candidates.push(candidate);
            }
        }
        let next = result
            .get("nextPageCursor")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|cursor| !cursor.is_empty())
            .map(str::to_owned);
        Ok((candidates, next))
    }
}

impl VenueAdapter for BybitAdapter {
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
        let compact: String = input
            .trim()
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

    fn canonical_instrument(
        &self,
        input: &str,
        market_type: MarketType,
        expiry: Option<Expiry>,
    ) -> Option<CanonicalSymbol> {
        if market_type == MarketType::Spot {
            return if expiry.is_none() {
                self.canonical_symbol(input)
            } else {
                None
            };
        }
        let ticker = input.trim().to_ascii_uppercase();
        let (display, description, base, quote, style) =
            derivative_identity(&ticker, market_type, expiry)?;
        CanonicalSymbol::for_instrument(
            VENUE,
            ticker.clone(),
            ticker,
            display,
            base,
            quote,
            description,
            market_type,
            expiry,
            style,
            VolumeUnit::BaseAsset,
            None,
        )
        .ok()
    }

    fn symbols_request(&self) -> Option<HttpRequest> {
        let category = self.categories.first()?;
        let url = endpoint_url(
            format!(
                "{}/v5/market/instruments-info?category={}&limit={PAGE_MAX}",
                self.rest_base,
                category.as_str()
            ),
            ID,
            "instruments-info",
        )
        .ok()?;
        Some(symbols_get(url, MAX_SYMBOLS_PAGE_BYTES))
    }

    fn parse_symbols(&self, body: &[u8]) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let category = self
            .categories
            .first()
            .copied()
            .unwrap_or(BybitCategory::Spot);
        let (symbols, _) = self.parse_symbols_page(body, category)?;
        Ok(finalize_symbols(self, symbols))
    }

    fn fetch_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let mut collected = Vec::new();
        for category in &self.categories {
            let mut cursor: Option<String> = None;
            let mut seen: BTreeSet<String> = BTreeSet::new();
            for _page in 0..MAX_SYMBOL_PAGES {
                if cancel.is_cancelled() {
                    return Err(err("symbol discovery was cancelled"));
                }
                let mut url = format!(
                    "{}/v5/market/instruments-info?category={}&limit={PAGE_MAX}",
                    self.rest_base,
                    category.as_str()
                );
                if let Some(current) = &cursor {
                    url.push_str("&nextPageCursor=");
                    url.push_str(&encode_query_value(current));
                }
                let url: Url = endpoint_url(url, ID, "instruments-info")?;
                let request = symbols_get(url, MAX_SYMBOLS_PAGE_BYTES);
                let response =
                    send_symbols_request(self, client, &request, cancel, "instruments-info")?;
                let (symbols, next) = self.parse_symbols_page(&response.body, *category)?;
                if collected.len().saturating_add(symbols.len()) > MAX_SYMBOLS * 2 {
                    return Err(err(format!(
                        "instruments-info returned more than {} entries",
                        MAX_SYMBOLS * 2
                    )));
                }
                collected.extend(symbols);
                match next {
                    Some(next_cursor) => {
                        if !seen.insert(next_cursor.clone()) {
                            return Err(err("instruments-info pagination cursor repeated"));
                        }
                        cursor = Some(next_cursor);
                    }
                    None => {
                        cursor = None;
                        break;
                    }
                }
            }
            if cursor.is_some() {
                return Err(err(format!(
                    "instruments-info {} pagination exceeded {MAX_SYMBOL_PAGES} pages",
                    category.as_str()
                )));
            }
        }
        Ok(finalize_symbols(self, collected))
    }

    fn server_time_request(&self) -> Option<HttpRequest> {
        let url = endpoint_url(format!("{}/v5/market/time", self.rest_base), ID, "time").ok()?;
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
        let code = value_i64(
            field(object, "retCode", ID, "server time")?,
            ID,
            "server time retCode",
        )?;
        if code != 0 {
            let message = object
                .get("retMsg")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(err(format!("Bybit returned retCode {code}: {message}")));
        }
        if let Some(result) = object.get("result").and_then(Value::as_object) {
            if let Some(nanos) = optional_i64(result, "timeNano", ID, "server time")?
                && nanos > 0
            {
                return require_positive(ID, nanos / 1_000_000, "server time");
            }
            if let Some(micros) = optional_i64(result, "timeMicro", ID, "server time")?
                && micros > 0
            {
                return require_positive(ID, micros / 1_000, "server time");
            }
            if let Some(seconds) = optional_i64(result, "timeSecond", ID, "server time")?
                && seconds > 0
            {
                let millis = seconds
                    .checked_mul(1_000)
                    .ok_or_else(|| err("server time overflows milliseconds"))?;
                return require_positive(ID, millis, "server time");
            }
        }
        let millis = optional_i64(object, "time", ID, "server time")?.ok_or_else(|| {
            err("server time: missing result.timeNano/timeMicro/timeSecond and top-level time")
        })?;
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
                "requested {limit} bars for {} but Bybit can fetch at most {cap} bars for {}",
                series,
                series.timeframe().code()
            )));
        }
        let category = self.category_for(&plan.canonical)?;
        let count = page_base_count(limit, plan.base_timeframe, plan.target_timeframe, PAGE_MAX);
        let mut url = format!(
            "{}/v5/market/kline?category={}&symbol={}&interval={}&limit={count}",
            self.rest_base,
            category.as_str(),
            plan.canonical.venue_symbol(),
            plan.support.venue_interval()
        );
        if let Some(end) = end_time {
            url.push_str(&format!("&end={end}"));
        }
        let url: Url = endpoint_url(url, ID, "kline")?;
        Ok(history_get(url, ID))
    }

    fn parse_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        let plan = plan_series(self, series)?;
        let value = parse_json_value(body, ID, "kline")?;
        let object = as_object(&value, ID, "kline")?;
        let code = value_i64(field(object, "retCode", ID, "kline")?, ID, "kline retCode")?;
        if code != 0 {
            let message = object
                .get("retMsg")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(err(format!("Bybit returned retCode {code}: {message}")));
        }
        let result = as_object(field(object, "result", ID, "kline")?, ID, "kline result")?;
        let list = as_array(field(result, "list", ID, "kline result")?, ID, "kline list")?;
        let category = self.category_for(&plan.canonical)?;
        let mut bars = Vec::with_capacity(list.len());
        for row in list {
            bars.push(Self::parse_history_row(row, category)?);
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
        let category = self.category_for(&plan.canonical)?;
        let url = endpoint_url(format!("{}{}", self.ws_base, category.ws_path()), ID, "ws")?;
        let topic = format!(
            "kline.{}.{}",
            plan.support.venue_interval(),
            plan.canonical.venue_symbol()
        );
        let subscribe = format!("{{\"op\":\"subscribe\",\"args\":[\"{topic}\"]}}");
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
        let category = self.category_for(&plan.canonical)?;
        let value = parse_json_text(message, ID, "ws")?;
        let object = as_object(&value, ID, "ws")?;
        Self::check_envelope(object)?;
        if object.get("op").and_then(Value::as_str) == Some("pong") {
            return Ok(Vec::new());
        }
        let Some(topic_value) = object.get("topic") else {
            if object.contains_key("op")
                || object.contains_key("success")
                || object.contains_key("ret_msg")
            {
                return Ok(Vec::new());
            }
            return Err(err("ws frame has neither a topic nor a control op"));
        };
        let topic = value_str(topic_value, ID, "ws topic")?;
        let expected_topic = format!(
            "kline.{}.{}",
            plan.support.venue_interval(),
            plan.canonical.venue_symbol()
        );
        if topic != expected_topic {
            return Ok(Vec::new());
        }
        let data = as_array(field(object, "data", ID, "ws kline")?, ID, "ws kline data")?;
        let mut updates = Vec::new();
        for item in data {
            let raw = Self::parse_ws_candle(item, category)?;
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
        let category = self.category_for(&canonical)?;
        let url = endpoint_url(
            format!("{}{}", self.ws_base, category.ws_path()),
            ID,
            "trade ws",
        )?;
        let topic = format!("publicTrade.{}", canonical.venue_symbol());
        let subscribe = format!("{{\"op\":\"subscribe\",\"args\":[\"{topic}\"]}}");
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
        Self::check_envelope(object)?;
        if object.get("op").and_then(Value::as_str) == Some("pong") {
            return Ok(Vec::new());
        }
        let Some(topic_value) = object.get("topic") else {
            if object.contains_key("op")
                || object.contains_key("success")
                || object.contains_key("ret_msg")
            {
                return Ok(Vec::new());
            }
            return Err(err("ws trade frame has neither a topic nor a control op"));
        };
        let topic = value_str(topic_value, ID, "ws trade topic")?;
        let expected_topic = format!("publicTrade.{}", canonical.venue_symbol());
        if topic != expected_topic {
            return Ok(Vec::new());
        }
        let data = as_array(field(object, "data", ID, "ws trade")?, ID, "ws trade data")?;
        let mut trades = Vec::with_capacity(data.len());
        for item in data {
            let entry = as_object(item, ID, "ws trade data")?;
            if let Some(symbol) = entry.get("s").and_then(Value::as_str)
                && symbol != canonical.venue_symbol()
            {
                continue;
            }
            let time = value_i64(field(entry, "T", ID, "ws trade")?, ID, "ws trade time")?;
            let side = value_str(field(entry, "S", ID, "ws trade")?, ID, "ws trade side")?;
            let side = match side {
                "Buy" => TradeSide::Buy,
                "Sell" => TradeSide::Sell,
                other => {
                    return Err(err(format!(
                        "unexpected Bybit trade side '{other}' (expected Buy or Sell)"
                    )));
                }
            };
            let quantity = value_f64(field(entry, "v", ID, "ws trade")?, ID, "ws trade quantity")?;
            let price = value_f64(field(entry, "p", ID, "ws trade")?, ID, "ws trade price")?;
            let id = value_str(field(entry, "i", ID, "ws trade")?, ID, "ws trade id")?;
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
        if limit > PAGE_MAX {
            return Err(err(format!(
                "requested {limit} trades but Bybit recent-trade returns at most {PAGE_MAX} trades per request"
            )));
        }
        if end_time.is_some() {
            return Err(err(
                "Bybit recent-trade returns only the newest trades and cannot page older history",
            ));
        }
        let category = self.category_for(&canonical)?;
        let url = format!(
            "{}/v5/market/recent-trade?category={}&symbol={}&limit={limit}",
            self.rest_base,
            category.as_str(),
            canonical.venue_symbol()
        );
        let url: Url = endpoint_url(url, ID, "recent-trade")?;
        Ok(history_get(url, ID))
    }

    fn parse_trade_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<Trade>, AdapterError> {
        let _ = plan_trade_series(self, series)?;
        let value = parse_json_value(body, ID, "recent-trade")?;
        let object = as_object(&value, ID, "recent-trade")?;
        let code = value_i64(
            field(object, "retCode", ID, "recent-trade")?,
            ID,
            "recent-trade retCode",
        )?;
        if code != 0 {
            let message = object
                .get("retMsg")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(err(format!("Bybit returned retCode {code}: {message}")));
        }
        let result = as_object(
            field(object, "result", ID, "recent-trade")?,
            ID,
            "recent-trade result",
        )?;
        let list = as_array(
            field(result, "list", ID, "recent-trade result")?,
            ID,
            "recent-trade list",
        )?;
        let mut trades = Vec::with_capacity(list.len());
        for row in list {
            let entry = as_object(row, ID, "recent-trade item")?;
            let time = value_i64(
                field(entry, "time", ID, "recent-trade item")?,
                ID,
                "recent-trade time",
            )?;
            let side = value_str(
                field(entry, "side", ID, "recent-trade item")?,
                ID,
                "recent-trade side",
            )?;
            let side = match side {
                "Buy" => TradeSide::Buy,
                "Sell" => TradeSide::Sell,
                other => {
                    return Err(err(format!(
                        "unexpected Bybit trade side '{other}' (expected Buy or Sell)"
                    )));
                }
            };
            let price = value_f64(
                field(entry, "price", ID, "recent-trade item")?,
                ID,
                "recent-trade price",
            )?;
            let quantity = value_f64(
                field(entry, "size", ID, "recent-trade item")?,
                ID,
                "recent-trade size",
            )?;
            let id = value_str(
                field(entry, "execId", ID, "recent-trade item")?,
                ID,
                "recent-trade execId",
            )?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::MAX_HISTORY_BODY_BYTES;

    const T0: i64 = 1_767_225_600_000;
    const W0: i64 = T0 - 3 * 86_400_000; // Monday 2025-12-29 00:00 UTC (Bybit weekly session)
    const MINUTE: i64 = 60_000;
    const DAY: i64 = 86_400_000;

    fn adapter() -> BybitAdapter {
        BybitAdapter::new().expect("bybit adapter")
    }

    fn key(timeframe: Timeframe) -> SeriesKey {
        SeriesKey::new("BYBIT", "BTCUSDT", timeframe).expect("series")
    }

    fn history_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/bybit/history.json")
    }

    fn ws_kline_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/bybit/ws_kline.json")
    }

    fn ws_trade_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/bybit/ws_trade.json")
    }

    fn daily_history(days: usize) -> Vec<u8> {
        let mut list = Vec::new();
        for day in (0..days).rev() {
            let time = W0 + day as i64 * DAY;
            let open = 100.0 + day as f64;
            list.push(serde_json::json!([
                time.to_string(),
                format!("{open}"),
                format!("{}", open + 2.0),
                format!("{}", open - 1.0),
                format!("{}", open + 0.5),
                "1.0",
                "100.0"
            ]));
        }
        serde_json::to_vec(&serde_json::json!({
            "retCode": 0,
            "retMsg": "OK",
            "result": {"category": "spot", "symbol": "BTCUSDT", "list": list},
            "retExtInfo": {},
            "time": T0
        }))
        .expect("json")
    }

    #[test]
    fn history_fixture_parses_and_sorts_newest_first() {
        let updates = adapter()
            .parse_history(&key(Timeframe::M1), history_fixture().as_bytes())
            .expect("parse");
        assert_eq!(updates.len(), 10);
        for (index, update) in updates.iter().enumerate() {
            match update {
                BarUpdate::Closed(series, bar) => {
                    assert_eq!(series.venue(), "BYBIT");
                    assert_eq!(bar.time(), T0 + index as i64 * MINUTE);
                    assert_eq!(bar.open(), 100.0 + index as f64);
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
            .expect("ws");
        assert_eq!(forming.len(), 1);
        match &forming[0] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert_eq!(bar.open(), 109.0);
                assert_eq!(bar.high(), 111.5);
                assert_eq!(bar.low(), 107.5);
                assert_eq!(bar.close(), 109.75);
                assert_eq!(bar.volume(), 19.0);
            }
            other => panic!("expected forming, got {other:?}"),
        }
        let closed_text = ws_kline_fixture().replace("\"confirm\": false", "\"confirm\": true");
        assert_ne!(closed_text, ws_kline_fixture());
        let closed = adapter()
            .handle_ws_message(&series, &closed_text)
            .expect("ws closed");
        assert!(matches!(&closed[0], BarUpdate::Closed(_, bar) if bar.time() == T0 + 9 * MINUTE));
    }

    #[test]
    fn ws_trade_ping_and_subscribe_ack_are_ignored() {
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
                .handle_ws_message(&series, r#"{"op":"pong","success":true}"#)
                .expect("pong")
                .is_empty()
        );
        assert!(
            adapter
                .handle_ws_message(
                    &series,
                    r#"{"success":true,"ret_msg":"subscribe","op":"subscribe"}"#
                )
                .expect("ack")
                .is_empty()
        );
        assert!(adapter.keepalive_message().is_some());
    }

    #[test]
    fn weekly_history_aggregates_daily_candles() {
        let updates = adapter()
            .parse_history(&key(Timeframe::W1), &daily_history(14))
            .expect("weekly");
        assert_eq!(updates.len(), 2);
        match &updates[0] {
            BarUpdate::Closed(_, bar) => {
                assert_eq!(bar.time(), W0);
                assert_eq!(bar.open(), 100.0);
                assert_eq!(bar.close(), 106.5);
                assert_eq!(bar.volume(), 7.0);
            }
            other => panic!("expected closed, got {other:?}"),
        }
        assert!(matches!(&updates[1], BarUpdate::Closed(_, bar) if bar.time() == W0 + 7 * DAY));
    }

    #[test]
    fn malformed_payloads_and_venue_errors_are_rejected() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        for body in [
            &b""[..],
            b"not json",
            b"{}",
            br#"{"retCode":0}"#,
            br#"{"retCode":0,"result":{"list":{}}}"#,
            br#"{"retCode":10001,"retMsg":"bad symbol","result":{}}"#,
            br#"{"retCode":0,"result":{"list":[["1","2"]]}}"#,
            br#"{"retCode":0,"result":{"list":[["1","2","1","0.5","1","1"]]}}"#,
            br#"{"retCode":0,"result":{"list":[["bad","2","3","1","1","1"]]}}"#,
        ] {
            assert!(adapter.parse_history(&series, body).is_err(), "{body:?}");
        }
        let huge = vec![b' '; MAX_HISTORY_BODY_BYTES + 1];
        assert!(adapter.parse_history(&series, &huge).is_err());

        for message in [
            "",
            "not json",
            "{}",
            r#"{"success":false,"ret_msg":"bad arg"}"#,
            r#"{"topic":"kline.1.BTCUSDT","data":[{"start":1}]}"#,
            r#"{"topic":"kline.1.BTCUSDT","data":[{"start":1,"open":"1","high":"0.5","low":"2","close":"1","volume":"1","confirm":false}]}"#,
        ] {
            assert!(
                adapter.handle_ws_message(&series, message).is_err(),
                "{message}"
            );
        }
        let other_topic = r#"{"topic":"kline.1.ETHUSDT","data":[{"start":1,"open":"1","high":"2","low":"0.5","close":"1","volume":"1","confirm":false}]}"#;
        assert!(
            adapter
                .handle_ws_message(&series, other_topic)
                .expect("other topic")
                .is_empty()
        );
    }

    #[test]
    fn symbol_mapping_and_requests() {
        let adapter = adapter();
        let btc = adapter.canonical_symbol("btc/usdt").expect("default");
        assert_eq!(btc.symbol(), "BTCUSDT");
        assert_eq!(btc.venue(), "BYBIT");
        let generic = adapter.canonical_symbol("pepeusdt").expect("generic");
        assert_eq!(generic.base(), "PEPE");
        assert_eq!(generic.quote(), "USDT");

        let custom = BybitAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9")
            .expect("endpoints");
        let series = key(Timeframe::M1);
        let request = custom
            .history_request(&series, 5, Some(123))
            .expect("request");
        assert_eq!(
            request.url().to_string(),
            "http://127.0.0.1:9/v5/market/kline?category=spot&symbol=BTCUSDT&interval=1&limit=6&end=123"
        );
        assert_eq!(custom.max_history_bars(Timeframe::W1), 1_428);
        assert!(custom.history_request(&series, 10_001, None).is_err());
        assert!(custom.history_request(&series, 0, None).is_err());
        let weekly = custom
            .history_request(&key(Timeframe::W1), 2, None)
            .expect("weekly");
        assert!(weekly.url().to_string().contains("interval=D"));
        assert!(weekly.url().to_string().contains("limit=22"));
        let subscription = custom.live_subscription(&series).expect("ws");
        assert_eq!(
            subscription.ws_url.to_string(),
            "ws://127.0.0.1:9/v5/public/spot"
        );
        assert_eq!(
            subscription.subscribe_messages,
            vec![r#"{"op":"subscribe","args":["kline.1.BTCUSDT"]}"#]
        );
        assert_eq!(subscription.keepalive_interval_ms, Some(20_000));
        assert_eq!(custom.keepalive_message(), Some(r#"{"op":"ping"}"#));
    }

    #[test]
    fn trade_feed_subscription_parsers_and_recent_only_request() {
        let adapter = BybitAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9")
            .expect("endpoints");
        let series = key(Timeframe::Ticks(10));
        adapter.validate_series(&series).expect("tick series");
        let sub = adapter.trade_subscription(&series).expect("trade sub");
        assert_eq!(sub.ws_url.to_string(), "ws://127.0.0.1:9/v5/public/spot");
        assert_eq!(
            sub.subscribe_messages,
            vec![r#"{"op":"subscribe","args":["publicTrade.BTCUSDT"]}"#]
        );
        let trades = adapter
            .parse_ws_trades(&series, ws_trade_fixture())
            .expect("ws trades");
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].time(), 1_767_226_141_000);
        assert_eq!(trades[0].price(), 109.5);
        assert_eq!(trades[0].quantity(), 0.1);
        assert_eq!(trades[0].side(), Some(TradeSide::Buy));
        assert_eq!(trades[0].id(), Some("trade-1"));
        assert!(
            adapter
                .parse_ws_trades(&series, r#"{"op":"pong","success":true}"#)
                .expect("pong")
                .is_empty()
        );
        let history = adapter
            .parse_trade_history(
                &series,
                include_str!("../../../fixtures/providers/bybit/trade_history.json").as_bytes(),
            )
            .expect("trade history");
        assert_eq!(history.len(), 4);
        assert_eq!(history[0].id(), Some("trade-4"));
        assert_eq!(history[0].side(), Some(TradeSide::Sell));
        assert_eq!(history[1].time(), 1_767_226_143_000);
        let request = adapter
            .trade_history_request(&series, 1_000, None)
            .expect("request");
        assert_eq!(
            request.url().to_string(),
            "http://127.0.0.1:9/v5/market/recent-trade?category=spot&symbol=BTCUSDT&limit=1000"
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
