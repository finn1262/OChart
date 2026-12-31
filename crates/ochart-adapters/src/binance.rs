//! Binance keyless public market-data adapter (spot, USDⓈ-M and COIN-M).
//!
//! Spot uses the market-data-only hosts https://data-api.binance.vision (REST) and
//! wss://data-stream.binance.vision (WebSocket). USDⓈ-M linear futures use
//! https://fapi.binance.com and wss://fstream.binance.com/market/ws; COIN-M inverse futures
//! use https://dapi.binance.com and wss://dstream.binance.com. No API key, account or
//! signature is used. All three markets share one [BinanceAdapter] while keeping distinct
//! canonical [SeriesKey] identities, caches and WebSocket streams.

use ochart_core::{
    BarUpdate, ContractStyle, Expiry, MarketType, SeriesKey, Time, Timeframe, Trade, TradeSide,
    VolumeUnit,
};
use ochart_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, Url};
use ochart_sdk::AdapterError;
use serde_json::{Map, Value};

use crate::adapter::{SeriesPlan, VenueAdapter, history_cap_for, plan_series, plan_trade_series};
use crate::descriptor::{
    AssetClass, IntervalMode, RateLimitSpec, TradeHistorySupport, VenueDescriptor,
    VenueDescriptorBuilder,
};
use crate::discovery::{
    MAX_SERVER_TIME_BODY_BYTES, MAX_SYMBOLS_BODY_BYTES, finalize_symbols, require_positive,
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
    value_bool, value_f64, value_i64, value_str,
};
use crate::subscription::LiveSubscription;
use crate::symbol::{
    CanonicalSymbol, default_symbols_from_table, find_default_symbol,
    has_valid_identifier_characters, split_quote_suffix,
};

const ID: &str = "binance";
const VENUE: &str = "BINANCE";
const SPOT_REST_BASE: &str = "https://data-api.binance.vision";
const SPOT_WS_BASE: &str = "wss://data-stream.binance.vision";
const USDM_REST_BASE: &str = "https://fapi.binance.com";
const USDM_WS_BASE: &str = "wss://fstream.binance.com";
const COINM_REST_BASE: &str = "https://dapi.binance.com";
const COINM_WS_BASE: &str = "wss://dstream.binance.com";
/// Quotes observed on USDⓈ-M crypto perpetual and delivery futures.
const LINEAR_QUOTES: &[&str] = &["USDT", "USDC"];
/// COIN-M inverse contracts are always quoted in USD and margined in the base asset.
const INVERSE_QUOTE: &str = "USD";

/// One of Binance's three keyless public market-data venues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum BinanceMarket {
    /// Spot pairs on `data-api.binance.vision` / `data-stream.binance.vision`.
    Spot,
    /// USDⓈ-M linear futures on `fapi.binance.com` / `fstream.binance.com`.
    UsdM,
    /// COIN-M inverse futures on `dapi.binance.com` / `dstream.binance.com`.
    CoinM,
}

impl BinanceMarket {
    fn from_id(id: &str) -> Option<Self> {
        match id.trim() {
            "spot" => Some(Self::Spot),
            "usd-m" => Some(Self::UsdM),
            "coin-m" => Some(Self::CoinM),
            _ => None,
        }
    }

    /// REST path prefix for this market's versioned API.
    const fn rest_prefix(self) -> &'static str {
        match self {
            Self::Spot => "/api/v3",
            Self::UsdM => "/fapi/v1",
            Self::CoinM => "/dapi/v1",
        }
    }

    /// WebSocket path prefix before `/<stream>`.
    ///
    /// USDⓈ-M market streams are routed through `/market/ws`; the legacy unrouted path
    /// was retired for market streams on 2026-04-23.
    const fn ws_prefix(self) -> &'static str {
        match self {
            Self::Spot | Self::CoinM => "/ws",
            Self::UsdM => "/market/ws",
        }
    }

    /// Contract settlement style for this market.
    const fn contract_style(self) -> ContractStyle {
        match self {
            Self::Spot => ContractStyle::Spot,
            Self::UsdM => ContractStyle::Linear,
            Self::CoinM => ContractStyle::Inverse,
        }
    }

    /// Public trade stream name suffix (`@trade` on spot, `@aggTrade` on futures).
    const fn trade_stream(self) -> &'static str {
        match self {
            Self::Spot => "trade",
            Self::UsdM | Self::CoinM => "aggTrade",
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Spot => 0,
            Self::UsdM => 1,
            Self::CoinM => 2,
        }
    }
}

/// Validated REST and WebSocket base URLs for one Binance market.
#[derive(Debug, Clone)]
struct BinanceMarketEndpoints {
    rest_base: String,
    ws_base: String,
}

impl BinanceMarketEndpoints {
    /// Creates validated endpoints for one market, accepting `http(s)://` and `ws(s)://`.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when either URL is invalid or uses the wrong scheme.
    fn new(rest_base: &str, ws_base: &str) -> Result<Self, AdapterError> {
        Ok(Self {
            rest_base: validate_rest_base(rest_base, ID)?,
            ws_base: validate_ws_base(ws_base, ID)?,
        })
    }

    /// REST base URL without a trailing slash.
    fn rest_base(&self) -> &str {
        &self.rest_base
    }

    /// WebSocket base URL without a trailing slash.
    fn ws_base(&self) -> &str {
        &self.ws_base
    }
}

/// Normalises input for derivative identity lookup; keeps `_` for `_PERP` and `_YYMMDD`.
fn derivative_compact(input: &str) -> String {
    input
        .trim()
        .chars()
        .filter(|character| !matches!(character, '/' | '-'))
        .collect::<String>()
        .to_ascii_uppercase()
}

/// Six-digit `YYMMDD` suffix matching a UTC expiry date.
fn dated_suffix(expiry: Expiry) -> String {
    let text = expiry.to_string();
    format!("{}{}{}", &text[2..4], &text[5..7], &text[8..10])
}

fn expiry_from_suffix(suffix: &str) -> Option<Expiry> {
    let bytes = suffix.as_bytes();
    if bytes.len() != 6 || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let year = 2000 + i64::from(bytes[0] - b'0') * 10 + i64::from(bytes[1] - b'0');
    let month = i64::from(bytes[2] - b'0') * 10 + i64::from(bytes[3] - b'0');
    let day = i64::from(bytes[4] - b'0') * 10 + i64::from(bytes[5] - b'0');
    Expiry::parse(&format!("{year:04}-{month:02}-{day:02}")).ok()
}

/// Documented COIN-M contract notional in USD per contract (BTC = 100 USD, others = 10 USD).
///
/// Discovery uses the authoritative `contractSize` from `/dapi/v1/exchangeInfo`; this
/// fallback keeps offline identity mapping and trade-volume conversion honest.
fn coin_m_contract_size(base: &str) -> f64 {
    if base.eq_ignore_ascii_case("BTC") {
        100.0
    } else {
        10.0
    }
}

fn split_linear_quote(compact: &str) -> Option<(String, String)> {
    let (base, quote) = split_quote_suffix(compact, LINEAR_QUOTES)?;
    (!base.is_empty()).then_some((base, quote))
}

fn split_inverse_quote(compact: &str) -> Option<(String, String)> {
    let (base, quote) = split_quote_suffix(compact, &[INVERSE_QUOTE])?;
    (!base.is_empty() && quote == INVERSE_QUOTE).then_some((base, quote))
}

/// Builds a full-identity derivative symbol used by both discovery and offline mapping.
fn build_derivative(
    symbol: &str,
    base: &str,
    quote: &str,
    market_type: MarketType,
    expiry: Option<Expiry>,
    style: ContractStyle,
    contract_size: Option<f64>,
) -> Result<CanonicalSymbol, AdapterError> {
    let description = match (market_type, expiry) {
        (MarketType::Perpetual, None) => format!("{base} / {quote} Perpetual"),
        (MarketType::Future, Some(expiry)) => format!("{base} / {quote} {expiry} Future"),
        _ => {
            return Err(err(
                "Binance derivative requires perpetual or dated future identity",
            ));
        }
    };
    // Candles are normalised to base-asset volume (USDⓈ-M field 5, COIN-M field 7), so
    // contract_size is metadata for inverse notional/trade conversion, not a candle multiplier.
    CanonicalSymbol::for_instrument(
        VENUE,
        symbol,
        symbol,
        format!("{base}/{quote}"),
        base,
        quote,
        description,
        market_type,
        expiry,
        style,
        VolumeUnit::BaseAsset,
        contract_size,
    )
}

fn market_for_canonical(canonical: &CanonicalSymbol) -> BinanceMarket {
    match (canonical.market_type(), canonical.contract_style()) {
        (MarketType::Spot, _) => BinanceMarket::Spot,
        (_, ContractStyle::Inverse) => BinanceMarket::CoinM,
        _ => BinanceMarket::UsdM,
    }
}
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
        "Binance keyless limit: 6,000 request weight/min/IP on spot and 2,400 request weight/min/IP on USDⓈ-M and COIN-M futures; klines weigh 2-4. OChart self-imposes 1 req/s with burst 5 (at most 300 weight/min).",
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
            "GET /api/v3/klines (spot), /fapi/v1/klines (USDⓈ-M) and /dapi/v1/klines (COIN-M): 1,000 bars per request, paged backwards with endTime. COIN-M field 5 is contract volume and field 7 is base-asset volume; OChart uses field 7. Binance native 1w candles open Monday 00:00 UTC and are not aligned with OChart epoch-aligned weekly buckets, so W1 is aggregated from native 1d candles (10,000 base bars give at most 1,428 weeks per fetch). Dated futures past their UTC delivery date are rejected.",
        )
        .trade_feed(
            TradeHistorySupport::TimeRange { max_trades: 1_000 },
            "GET /aggTrades on /api/v3 (spot), /fapi/v1 (USDⓈ-M) and /dapi/v1 (COIN-M): up to 1,000 aggregate trades per request, paged backwards with endTime. Spot WS <symbol>@trade carries t (trade id), p, q (base quantity), T and m (m=true means the aggressor sold); futures WS <symbol>@aggTrade carries a (aggregate id), p, q, T and m, with COIN-M q in contracts converted to base asset via contractSize / price.",
        )
        .rate_limit(rate)
        .terms_class(
            "Binance API Market Data Terms v1.0 (4 Dec 2026): CC BY-NC-SA 4.0, attribution and share-alike, non-commercial; commercial use needs a licence; live public display unconfirmed (#567). Keyless local instance only. Derivatives additionally expose Binance's public futures endpoints under the same terms snapshot (verified 2026-12-30).",
        )
        .attribution_text(
            "Binance public market data via data-api.binance.vision, fapi.binance.com and dapi.binance.com (WS data-stream.binance.vision, fstream.binance.com/market/ws and dstream.binance.com). Binance API Market Data Terms v1.0 apply; not affiliated with or endorsed by Binance.",
        )
        .docs_url("https://developers.binance.com/docs/binance-spot-api-docs")
        .payload_notes(
            "REST klines are positional arrays [openTime, open, high, low, close, volume, closeTime, ...]: volume is base asset on spot and USDⓈ-M, while COIN-M field 5 is contracts and field 7 is base-asset volume. WS kline events carry k.x (true = closed, false = forming), k.v as base-asset volume on spot/USDⓈ-M and k.q as base-asset volume on COIN-M; USDⓈ-M market streams use the routed /market/ws path. Stream names use lower-case symbols (btcusdt@kline_1m, btcusd_perp@kline_1m). REST klines have no closed flag; fetch_history derives forming from the cutoff. Spot uses market-data-only hosts by default.",
        )
        .build()
}

/// Keyless Binance market-data adapter covering spot, USDⓈ-M linear futures and
/// COIN-M inverse futures (perpetual and dated delivery).
pub struct BinanceAdapter {
    descriptor: VenueDescriptor,
    endpoints: [BinanceMarketEndpoints; 3],
    throttle: HistoryThrottle,
    live: LiveAggregator,
}

impl BinanceAdapter {
    /// Creates the adapter with Binance's production keyless endpoints for all three markets.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when built-in descriptor metadata fails validation.
    pub fn new() -> Result<Self, AdapterError> {
        Self::with_market_endpoints(
            SPOT_REST_BASE,
            SPOT_WS_BASE,
            USDM_REST_BASE,
            USDM_WS_BASE,
            COINM_REST_BASE,
            COINM_WS_BASE,
        )
    }

    /// Creates the adapter against custom spot REST and WebSocket base URLs, keeping the
    /// production USDⓈ-M and COIN-M endpoints.
    ///
    /// Intended for local mock servers in tests and for diagnostics; production callers use
    /// [BinanceAdapter::new] and multi-market tests use [BinanceAdapter::with_market_endpoints].
    ///
    /// # Errors
    ///
    /// Returns an adapter error when a base URL is invalid or uses the wrong scheme.
    pub fn with_endpoints(rest_base: &str, ws_base: &str) -> Result<Self, AdapterError> {
        Self::with_market_endpoints(
            rest_base,
            ws_base,
            USDM_REST_BASE,
            USDM_WS_BASE,
            COINM_REST_BASE,
            COINM_WS_BASE,
        )
    }

    /// Creates the adapter with explicit REST and WebSocket base URLs for spot, USDⓈ-M
    /// and COIN-M, in that order.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when descriptor metadata or any endpoint fails validation.
    #[allow(clippy::too_many_arguments)]
    pub fn with_market_endpoints(
        spot_rest: &str,
        spot_ws: &str,
        usd_m_rest: &str,
        usd_m_ws: &str,
        coin_m_rest: &str,
        coin_m_ws: &str,
    ) -> Result<Self, AdapterError> {
        let descriptor = build_descriptor()?;
        let throttle = HistoryThrottle::new(ID, descriptor.primary_rate_limit()?)?;
        let session = descriptor.session_calendar();
        Ok(Self {
            descriptor,
            endpoints: [
                BinanceMarketEndpoints::new(spot_rest, spot_ws)?,
                BinanceMarketEndpoints::new(usd_m_rest, usd_m_ws)?,
                BinanceMarketEndpoints::new(coin_m_rest, coin_m_ws)?,
            ],
            throttle,
            live: LiveAggregator::with_session(ID, session),
        })
    }

    /// Validated REST and WebSocket endpoints for one market (`spot`, `usd-m`, `coin-m`).
    fn endpoints(&self, market: BinanceMarket) -> &BinanceMarketEndpoints {
        &self.endpoints[market.index()]
    }

    fn parse_market(market: &str) -> Result<BinanceMarket, AdapterError> {
        BinanceMarket::from_id(market).ok_or_else(|| {
            err(format!(
                "unknown Binance market '{market}' (expected spot, usd-m or coin-m)"
            ))
        })
    }

    /// Builds a bounded REST URL for one market path.
    fn rest_url(&self, market: BinanceMarket, path: &str) -> String {
        format!(
            "{}{}{path}",
            self.endpoints(market).rest_base(),
            market.rest_prefix()
        )
    }

    /// Builds a WebSocket URL for one market stream.
    fn ws_url(
        &self,
        market: BinanceMarket,
        stream: &str,
        context: &'static str,
    ) -> Result<Url, AdapterError> {
        endpoint_url(
            format!(
                "{}{}/{stream}",
                self.endpoints(market).ws_base(),
                market.ws_prefix()
            ),
            ID,
            context,
        )
    }

    /// Resolves the market and timeframe plan for one candle or tick series.
    fn route_for_series(
        &self,
        series: &SeriesKey,
    ) -> Result<(BinanceMarket, SeriesPlan), AdapterError> {
        let plan = plan_series(self, series)?;
        Ok((market_for_canonical(&plan.canonical), plan))
    }

    /// Resolves the market and canonical instrument for one tick/trade series.
    fn route_for_trade_series(
        &self,
        series: &SeriesKey,
    ) -> Result<(BinanceMarket, CanonicalSymbol), AdapterError> {
        let canonical = plan_trade_series(self, series)?;
        Ok((market_for_canonical(&canonical), canonical))
    }

    /// Builds the bounded exchangeInfo request for one market (`spot`, `usd-m`, `coin-m`).
    ///
    /// # Errors
    ///
    /// Returns an adapter error when the market id is unknown.
    pub fn market_symbols_request(&self, market: &str) -> Result<HttpRequest, AdapterError> {
        let market = Self::parse_market(market)?;
        let url = endpoint_url(self.rest_url(market, "/exchangeInfo"), ID, "exchangeInfo")?;
        Ok(symbols_get(url, MAX_SYMBOLS_BODY_BYTES))
    }

    /// Parses one market's exchangeInfo body into active crypto canonical symbols.
    ///
    /// # Errors
    ///
    /// Returns an adapter error for an unknown market, or malformed or oversized payloads.
    pub fn parse_market_symbols(
        &self,
        market: &str,
        body: &[u8],
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let market = Self::parse_market(market)?;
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
            match market {
                BinanceMarket::Spot => {
                    if let Some(candidate) = Self::parse_spot_entry(entry)? {
                        candidates.push(candidate);
                    }
                }
                BinanceMarket::UsdM | BinanceMarket::CoinM => {
                    if let Some(candidate) = Self::parse_derivative_entry(market, entry)? {
                        candidates.push(candidate);
                    }
                }
            }
        }
        Ok(finalize_symbols(self, candidates))
    }

    fn parse_spot_entry(
        entry: &Map<String, Value>,
    ) -> Result<Option<CanonicalSymbol>, AdapterError> {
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
            return Ok(None);
        }
        let quote = value_str(
            field(entry, "quoteAsset", ID, "exchangeInfo symbol")?,
            ID,
            "quoteAsset",
        )?;
        if !QUOTE_ASSETS.contains(&quote) {
            return Ok(None);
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
        Ok(CanonicalSymbol::new(
            VENUE,
            symbol,
            symbol,
            format!("{base}/{quote}"),
            base,
            quote,
        )
        .ok())
    }

    /// Parses one USDⓈ-M or COIN-M exchangeInfo row, rejecting non-crypto, non-TRADING
    /// and expired delivery contracts.
    fn parse_derivative_entry(
        market: BinanceMarket,
        entry: &Map<String, Value>,
    ) -> Result<Option<CanonicalSymbol>, AdapterError> {
        let status_key = if market == BinanceMarket::CoinM {
            "contractStatus"
        } else {
            "status"
        };
        if entry.get(status_key).and_then(Value::as_str) != Some("TRADING") {
            return Ok(None);
        }
        // TRADIFI_PERPETUAL (XAUUSDT, TSLAUSDT, ...) and index contracts are excluded.
        if entry.get("underlyingType").and_then(Value::as_str) != Some("COIN") {
            return Ok(None);
        }
        let Some(contract_type) = entry.get("contractType").and_then(Value::as_str) else {
            return Ok(None);
        };
        let (market_type, expiry) = match contract_type {
            "PERPETUAL" => (MarketType::Perpetual, None),
            "CURRENT_QUARTER" | "NEXT_QUARTER" => {
                let delivery = value_i64(
                    field(entry, "deliveryDate", ID, "exchangeInfo symbol")?,
                    ID,
                    "deliveryDate",
                )?;
                let Some(expiry) = Expiry::from_utc_ms(delivery) else {
                    return Ok(None);
                };
                if expiry.is_expired_at(now_ms()) {
                    return Ok(None);
                }
                (MarketType::Future, Some(expiry))
            }
            _ => return Ok(None),
        };
        let symbol = value_str(
            field(entry, "symbol", ID, "exchangeInfo symbol")?,
            ID,
            "symbol",
        )?;
        let expected_suffix = match (market_type, expiry) {
            (MarketType::Perpetual, None) if market == BinanceMarket::CoinM => "_PERP".to_owned(),
            (MarketType::Perpetual, None) => String::new(),
            (MarketType::Future, Some(expiry)) => format!("_{}", dated_suffix(expiry)),
            _ => return Ok(None),
        };
        if !symbol.ends_with(&expected_suffix) {
            return Ok(None);
        }
        let base = value_str(
            field(entry, "baseAsset", ID, "exchangeInfo symbol")?,
            ID,
            "baseAsset",
        )?;
        let quote = value_str(
            field(entry, "quoteAsset", ID, "exchangeInfo symbol")?,
            ID,
            "quoteAsset",
        )?;
        let contract_size = match market {
            BinanceMarket::UsdM => {
                if !LINEAR_QUOTES.contains(&quote) {
                    return Ok(None);
                }
                None
            }
            BinanceMarket::CoinM => {
                if quote != INVERSE_QUOTE {
                    return Ok(None);
                }
                let size = value_f64(
                    field(entry, "contractSize", ID, "exchangeInfo symbol")?,
                    ID,
                    "contractSize",
                )?;
                if !size.is_finite() || size <= 0.0 {
                    return Ok(None);
                }
                Some(size)
            }
            BinanceMarket::Spot => return Ok(None),
        };
        Ok(build_derivative(
            symbol,
            base,
            quote,
            market_type,
            expiry,
            market.contract_style(),
            contract_size,
        )
        .ok())
    }

    /// Fetches the active crypto instrument list for one market (`spot`, `usd-m`, `coin-m`).
    ///
    /// # Errors
    ///
    /// Returns an adapter error on an unknown market, cancellation, non-2xx HTTP status or
    /// malformed payload.
    pub fn fetch_market_symbols(
        &self,
        client: &HttpClient,
        market: &str,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let request = self.market_symbols_request(market)?;
        let response = send_symbols_request(self, client, &request, cancel, "symbol discovery")?;
        self.parse_market_symbols(market, &response.body)
    }

    /// Fetches the combined active crypto instrument list across spot, USDⓈ-M and COIN-M.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when any market's discovery fails.
    pub fn fetch_all_markets_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let mut candidates = Vec::new();
        for market in ["spot", "usd-m", "coin-m"] {
            candidates.extend(self.fetch_market_symbols(client, market, cancel)?);
        }
        Ok(finalize_symbols(self, candidates))
    }

    /// Builds the bounded server-clock request for one market (`spot`, `usd-m`, `coin-m`).
    ///
    /// # Errors
    ///
    /// Returns an adapter error when the market id is unknown.
    pub fn market_server_time_request(&self, market: &str) -> Result<HttpRequest, AdapterError> {
        let market = Self::parse_market(market)?;
        let url = endpoint_url(self.rest_url(market, "/time"), ID, "time")?;
        Ok(server_time_get(url))
    }

    /// Fetches the current server clock for one market as UTC epoch milliseconds.
    ///
    /// # Errors
    ///
    /// Returns an adapter error on an unknown market, cancellation, HTTP failure or a
    /// malformed timestamp.
    pub fn fetch_market_server_time(
        &self,
        client: &HttpClient,
        market: &str,
        cancel: &CancelToken,
    ) -> Result<i64, AdapterError> {
        let request = self.market_server_time_request(market)?;
        let response = client.send(&request, cancel).map_err(|error| {
            AdapterError::new(format!("{ID}: server time request failed: {error}"))
        })?;
        self.parse_server_time_response(&response)
    }

    /// Parses one positional kline row using the market's base-asset volume field.
    fn parse_kline_row(row: &Value, market: BinanceMarket) -> Result<RawBar, AdapterError> {
        let Some(fields) = row.as_array() else {
            return Err(err("kline row is not an array"));
        };
        let [open_time, open, high, low, close, ..] = fields.as_slice() else {
            return Err(err("kline row has fewer than 6 fields"));
        };
        // COIN-M field 5 is contracts; field 7 is base asset volume. Spot and USDⓈ-M
        // already report base asset volume in field 5.
        let volume_value = if market == BinanceMarket::CoinM {
            fields
                .get(7)
                .ok_or_else(|| err("COIN-M kline row has fewer than 8 fields"))?
        } else {
            fields
                .get(5)
                .ok_or_else(|| err("kline row has fewer than 6 fields"))?
        };
        let time = value_i64(open_time, ID, "kline open time")?;
        let open = value_f64(open, ID, "kline open")?;
        let high = value_f64(high, ID, "kline high")?;
        let low = value_f64(low, ID, "kline low")?;
        let close = value_f64(close, ID, "kline close")?;
        let volume = value_f64(volume_value, ID, "kline volume")?;
        raw_bar_from_fields(
            time,
            [open, high, low, close, volume],
            BarStatus::Closed,
            ID,
            "kline",
        )
    }

    fn parse_klines(body: &[u8], market: BinanceMarket) -> Result<Vec<RawBar>, AdapterError> {
        let value = parse_json_value(body, ID, "klines")?;
        let rows = as_array(&value, ID, "klines")?;
        let mut bars = Vec::with_capacity(rows.len());
        for row in rows {
            bars.push(Self::parse_kline_row(row, market)?);
        }
        Ok(bars)
    }

    /// Converts a COIN-M contract quantity to base asset via `contractSize / price`.
    fn coin_m_base_quantity(
        quantity: f64,
        price: f64,
        canonical: &CanonicalSymbol,
        context: &str,
    ) -> Result<f64, AdapterError> {
        if !price.is_finite() || price <= 0.0 {
            return Err(err(format!("{context}: price must be finite and positive")));
        }
        let size = canonical
            .contract_size()
            .ok_or_else(|| err(format!("{context}: COIN-M contractSize is unavailable")))?;
        let converted = quantity * size / price;
        if !converted.is_finite() {
            return Err(err(format!("{context}: base quantity overflows")));
        }
        Ok(converted)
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
        let compact = derivative_compact(input);
        if let Some(found) = find_default_symbol(VENUE, DEFAULT_SYMBOLS, input)
            && found.symbol() == compact
        {
            return Some(found);
        }
        if has_valid_identifier_characters(&compact, &['_']) && compact.len() >= 3 {
            // COIN-M inverse perpetual, e.g. BTCUSD_PERP.
            if let Some(prefix) = compact.strip_suffix("_PERP")
                && let Some((base, quote)) = split_inverse_quote(prefix)
            {
                return build_derivative(
                    &compact,
                    &base,
                    &quote,
                    MarketType::Perpetual,
                    None,
                    ContractStyle::Inverse,
                    Some(coin_m_contract_size(&base)),
                )
                .ok();
            }
            // Dated delivery futures, e.g. BTCUSDT_270326 or BTCUSD_270326.
            if let Some((prefix, suffix)) = compact.rsplit_once('_')
                && let Some(expiry) = expiry_from_suffix(suffix)
            {
                if let Some((base, quote)) = split_inverse_quote(prefix) {
                    return build_derivative(
                        &compact,
                        &base,
                        &quote,
                        MarketType::Future,
                        Some(expiry),
                        ContractStyle::Inverse,
                        Some(coin_m_contract_size(&base)),
                    )
                    .ok();
                }
                if let Some((base, quote)) = split_linear_quote(prefix) {
                    return build_derivative(
                        &compact,
                        &base,
                        &quote,
                        MarketType::Future,
                        Some(expiry),
                        ContractStyle::Linear,
                        None,
                    )
                    .ok();
                }
            }
        }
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

    fn canonical_instrument(
        &self,
        input: &str,
        market_type: MarketType,
        expiry: Option<Expiry>,
    ) -> Option<CanonicalSymbol> {
        let compact = derivative_compact(input);
        if !has_valid_identifier_characters(&compact, &['_']) || compact.len() < 3 {
            return None;
        }
        match (market_type, expiry) {
            (MarketType::Spot, None) => {
                let mapped = self.canonical_symbol(input)?;
                // Legacy spot keys must never silently resolve to a derivative instrument.
                (mapped.market_type() == MarketType::Spot).then_some(mapped)
            }
            (MarketType::Perpetual, None) => {
                if let Some(prefix) = compact.strip_suffix("_PERP") {
                    let (base, quote) = split_inverse_quote(prefix)?;
                    build_derivative(
                        &compact,
                        &base,
                        &quote,
                        MarketType::Perpetual,
                        None,
                        ContractStyle::Inverse,
                        Some(coin_m_contract_size(&base)),
                    )
                    .ok()
                } else {
                    let (base, quote) = split_linear_quote(&compact)?;
                    build_derivative(
                        &compact,
                        &base,
                        &quote,
                        MarketType::Perpetual,
                        None,
                        ContractStyle::Linear,
                        None,
                    )
                    .ok()
                }
            }
            (MarketType::Future, Some(expiry)) => {
                let prefix = compact.strip_suffix(&format!("_{}", dated_suffix(expiry)))?;
                if let Some((base, quote)) = split_inverse_quote(prefix) {
                    build_derivative(
                        &compact,
                        &base,
                        &quote,
                        MarketType::Future,
                        Some(expiry),
                        ContractStyle::Inverse,
                        Some(coin_m_contract_size(&base)),
                    )
                    .ok()
                } else {
                    let (base, quote) = split_linear_quote(prefix)?;
                    build_derivative(
                        &compact,
                        &base,
                        &quote,
                        MarketType::Future,
                        Some(expiry),
                        ContractStyle::Linear,
                        None,
                    )
                    .ok()
                }
            }
            // A dated future requires an expiry; spot and perps must not carry one.
            _ => None,
        }
    }

    fn fetch_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        if self
            .endpoints
            .first()
            .is_some_and(|spot| spot.rest_base == SPOT_REST_BASE)
        {
            // Production Binance exposes spot, USDⓈ-M and COIN-M markets on three hosts;
            // discovery returns the complete multi-market catalog. Custom/mock endpoints keep
            // legacy spot-only discovery for deterministic fixtures.
            return self.fetch_all_markets_symbols(client, cancel);
        }
        let Some(request) = self.symbols_request() else {
            return Err(err("symbol discovery is not supported"));
        };
        let response = send_symbols_request(self, client, &request, cancel, "symbol discovery")?;
        self.parse_symbols(&response.body)
    }

    fn symbols_request(&self) -> Option<HttpRequest> {
        Some(
            self.market_symbols_request("spot")
                .expect("spot is a validated market id"),
        )
    }

    fn parse_symbols(&self, body: &[u8]) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        self.parse_market_symbols("spot", body)
    }

    fn server_time_request(&self) -> Option<HttpRequest> {
        Some(
            self.market_server_time_request("spot")
                .expect("spot is a validated market id"),
        )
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
        let (market, plan) = self.route_for_series(series)?;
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
            "{}/klines?symbol={}&interval={}&limit={count}",
            self.rest_url(market, ""),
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
        let (market, plan) = self.route_for_series(series)?;
        let bars = Self::parse_klines(body, market)?;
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
        let (market, plan) = self.route_for_series(series)?;
        let stream = format!(
            "{}@kline_{}",
            plan.canonical.venue_symbol().to_ascii_lowercase(),
            plan.support.venue_interval()
        );
        let url = self.ws_url(market, &stream, "ws")?;
        Ok(LiveSubscription::new(url, Vec::new(), Vec::new(), None))
    }

    fn handle_ws_message(
        &self,
        series: &SeriesKey,
        message: &str,
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        let (market, plan) = self.route_for_series(series)?;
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
        // COIN-M `k.v` counts contracts and `k.q` is base-asset volume; spot and USDⓈ-M
        // report base-asset volume in `k.v`.
        let volume_field = if market == BinanceMarket::CoinM {
            "q"
        } else {
            "v"
        };
        let volume = value_f64(
            field(kline, volume_field, ID, "ws kline volume")?,
            ID,
            "ws kline volume",
        )?;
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
        let (market, canonical) = self.route_for_trade_series(series)?;
        let stream = format!(
            "{}@{}",
            canonical.venue_symbol().to_ascii_lowercase(),
            market.trade_stream()
        );
        let url = self.ws_url(market, &stream, "trade ws")?;
        Ok(LiveSubscription::new(url, Vec::new(), Vec::new(), None))
    }

    fn parse_ws_trades(
        &self,
        series: &SeriesKey,
        message: &str,
    ) -> Result<Vec<Trade>, AdapterError> {
        let (market, canonical) = self.route_for_trade_series(series)?;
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
        if event != market.trade_stream() {
            return Ok(Vec::new());
        }
        let symbol = value_str(field(object, "s", ID, "ws trade")?, ID, "ws trade symbol")?;
        if symbol != canonical.venue_symbol() {
            return Ok(Vec::new());
        }
        // Spot uses individual trade ids (`t`) while futures stream aggregate ids (`a`).
        // Namespace them so the tick builder never mistakes an id collision for an overlap.
        let (id_key, prefix) = if market == BinanceMarket::Spot {
            ("t", "t:")
        } else {
            ("a", "a:")
        };
        let id = format!(
            "{prefix}{}",
            value_i64(field(object, id_key, ID, "ws trade")?, ID, "ws trade id")?
        );
        let price = value_f64(field(object, "p", ID, "ws trade")?, ID, "ws trade price")?;
        let raw_quantity = value_f64(field(object, "q", ID, "ws trade")?, ID, "ws trade quantity")?;
        let quantity = if market == BinanceMarket::CoinM {
            Self::coin_m_base_quantity(raw_quantity, price, &canonical, "ws aggTrade")?
        } else {
            raw_quantity
        };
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
        let (market, canonical) = self.route_for_trade_series(series)?;
        if limit == 0 {
            return Err(err("trade-history limit must be at least 1"));
        }
        if limit > PAGE_MAX {
            return Err(err(format!(
                "requested {limit} trades but Binance aggTrades returns at most {PAGE_MAX} trades per request"
            )));
        }
        let mut url = format!(
            "{}/aggTrades?symbol={}&limit={limit}",
            self.rest_url(market, ""),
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
        let (market, canonical) = self.route_for_trade_series(series)?;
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
            let raw_quantity =
                value_f64(field(entry, "q", ID, "aggTrade")?, ID, "aggTrade quantity")?;
            let quantity = if market == BinanceMarket::CoinM {
                Self::coin_m_base_quantity(raw_quantity, price, &canonical, "aggTrade")?
            } else {
                raw_quantity
            };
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
    const W0: i64 = T0 - 3 * 86_400_000; // Monday 2025-12-29 00:00 UTC (Binance weekly session)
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
            let time = W0 + day as i64 * DAY;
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
        let time = W0 + day * DAY;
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
                assert_eq!(bar.time(), W0);
                assert_eq!(
                    Timeframe::W1
                        .bucket_bounds_with_session(bar.time(), &adapter.session_calendar()),
                    Some((W0, W0 + 7 * DAY))
                );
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
                assert_eq!(bar.time(), W0 + 7 * DAY);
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
        assert_eq!(closed[0].time(), W0);
        assert_eq!(closed[0].close(), 106.5);
        assert_eq!(closed[0].volume(), 7.0);

        let forming = adapter
            .handle_ws_message(&series, &daily_ws_event(7, false))
            .expect("forming day");
        assert_eq!(forming.len(), 1);
        match &forming[0] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), W0 + 7 * DAY);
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
