//! Hyperliquid keyless public market-data adapter (perpetuals and spot).
//!
//! Perpetuals come from POST /info {"type":"meta"} and spot pairs from
//! POST /info {"type":"spotMeta"}. Spot candles and streams use the venue's spot coin:
//! `@<index>` for non-canonical pairs (for example `@107` for HYPE/USDC) or the pair
//! name (`PURR/USDC`) for canonical pairs. History: POST https://api.hyperliquid.xyz/info
//! with type candleSnapshot. Live: wss://api.hyperliquid.xyz/ws candle/trades subscriptions.
//! No API key, account or signature is used. Only the most recent 5,000 candles per interval
//! are available. Hyperliquid lists no dated futures.

use std::collections::HashMap;
use std::sync::RwLock;

use ochart_core::{
    BarUpdate, Expiry, MarketType, SeriesKey, SessionCalendar, Time, Timeframe, Trade, TradeSide,
    Weekday,
};
use ochart_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, Url};
use ochart_sdk::AdapterError;
use serde_json::{Value, json};

use crate::adapter::{VenueAdapter, plan_series, plan_trade_series};
use crate::descriptor::{
    AssetClass, ExchangeType, IntervalMode, RateLimitSpec, TradeHistorySupport, VenueDescriptor,
    VenueDescriptorBuilder,
};
use crate::discovery::{
    MAX_SERVER_TIME_BODY_BYTES, MAX_SYMBOLS_PAGE_BYTES, finalize_symbols, parse_http_date_ms,
    send_symbols_request, server_time_post, symbols_post,
};
use crate::history::{
    HistoryThrottle, endpoint_url, fetch_history as fetch_history_shared, history_post,
    page_base_count, validate_rest_base, validate_ws_base,
};
use crate::live::{RolloverStore, outcome_to_updates};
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

const ID: &str = "hyperliquid";
const VENUE: &str = "HYPERLIQUID";
const REST_BASE: &str = "https://api.hyperliquid.xyz";
const WS_BASE: &str = "wss://api.hyperliquid.xyz/ws";
const DEPTH_CAP: usize = 5_000;
const KEEPALIVE_MS: u64 = 50_000;
const KEEPALIVE_TEXT: &str = "{\"method\":\"ping\"}";
/// Defensive cap on cached `spotMeta` pair labels (live universe has ~363 pairs).
const MAX_SPOT_PAIRS: usize = 10_000;

/// Human-readable pair label resolved from `spotMeta` tokens for a `@<index>` coin.
#[derive(Debug, Clone)]
struct SpotPairInfo {
    display_name: String,
    base: String,
    quote: String,
}

/// True for a Hyperliquid spot coin: `@<index>` or `<BASE>/<QUOTE>`. Perpetual names
/// never carry `/` and never start with `@`, so spot and perp identities cannot collide.
fn is_spot_coin(input: &str) -> bool {
    if let Some(index) = input.strip_prefix('@') {
        return !index.is_empty()
            && index.len() <= 6
            && index.bytes().all(|byte| byte.is_ascii_digit());
    }
    match input.split_once('/') {
        Some((base, quote)) => {
            !base.is_empty()
                && !quote.is_empty()
                && !quote.contains('/')
                && has_valid_identifier_characters(base, &[])
                && has_valid_identifier_characters(quote, &[])
        }
        None => false,
    }
}

const DEFAULT_SYMBOLS: &[(&str, &str, &str, &str, &str)] = &[
    ("BTC", "BTC", "BTC-PERP", "BTC", "USD"),
    ("ETH", "ETH", "ETH-PERP", "ETH", "USD"),
    ("SOL", "SOL", "SOL-PERP", "SOL", "USD"),
    ("XRP", "XRP", "XRP-PERP", "XRP", "USD"),
    ("DOGE", "DOGE", "DOGE-PERP", "DOGE", "USD"),
    ("ADA", "ADA", "ADA-PERP", "ADA", "USD"),
    ("AVAX", "AVAX", "AVAX-PERP", "AVAX", "USD"),
    ("LINK", "LINK", "LINK-PERP", "LINK", "USD"),
];

fn err(message: impl AsRef<str>) -> AdapterError {
    crate::parse::adapter_error(ID, message)
}

fn descriptor_builder() -> VenueDescriptorBuilder {
    VenueDescriptor::builder(ID, VENUE, "Hyperliquid", AssetClass::Crypto)
        .exchange_type(ExchangeType::Decentralized)
}

fn build_descriptor() -> Result<VenueDescriptor, AdapterError> {
    let rate = RateLimitSpec::new(
        "history",
        1_200,
        60_000,
        1_200.0,
        1.0,
        3.0,
        "Hyperliquid keyless limit: 1,200 REST weight/min/IP for info requests. OChart self-imposes 1 req/s with burst 3 to stay well inside the weight budget.",
    )?;
    descriptor_builder()
        .interval(Timeframe::M1, "1m", IntervalMode::Native)
        .interval(Timeframe::M5, "5m", IntervalMode::Native)
        .interval(Timeframe::M15, "15m", IntervalMode::Native)
        .interval(Timeframe::M30, "30m", IntervalMode::Native)
        .interval(Timeframe::H1, "1h", IntervalMode::Native)
        .interval(Timeframe::H4, "4h", IntervalMode::Native)
        .interval(Timeframe::D1, "1d", IntervalMode::Native)
        .interval(Timeframe::W1, "1w", IntervalMode::Native)
        .session_calendar(
            SessionCalendar::new("UTC", 0, Weekday::Thursday)
                .expect("UTC Thursday weekly session"),
        )
        .history_note(
            "POST /info candleSnapshot returns at most the most recent 5,000 candles per interval (M1 about 3.5 days, H1 about 208 days) for both perpetual (meta) and spot (spotMeta) coins. Spot non-canonical pairs use @<index> coin names and canonical pairs use their pair name (for example PURR/USDC). Every timeframe is capped at 5,000 bars per fetch and larger requests are rejected explicitly. All eight OChart timeframes are native; the 1w interval opens Thursday 00:00 UTC and aligns with OChart epoch weekly buckets.",
        )
        .trade_feed(
            TradeHistorySupport::StreamOnly,
            "Live trades stream over WS channel trades (subscription type trades, coin); the public REST /info API exposes no trade-history endpoint. Tick bars therefore start from the first live trade observed, and trades missed while disconnected cannot be backfilled.",
        )
        .rate_limit(rate)
        .terms_class(
            "Hyperliquid Terms of Use: no market-data redistribution clause found in the 2026-12-25 snapshot - unverified for public display. Keyless local instance only.",
        )
        .attribution_text(
            "Hyperliquid public market data via api.hyperliquid.xyz. Hyperliquid Terms of Use apply; not affiliated with or endorsed by Hyperliquid.",
        )
        .docs_url("https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/info-endpoint")
        .payload_notes(
            "REST candleSnapshot returns [{t, T, s, i, o, h, l, c, v, n}] ascending with string OHLCV values; s echoes the requested perpetual name, spot @<index> coin or canonical spot pair name. The request window includes the buckets containing startTime and endTime and the response is capped at the latest 5,000 candles. WS candle frames carry the same object plus subscriptionResponse acknowledgements and carry no closed flag: the adapter tracks bucket rollover and emits a closed bar only when the next adjacent bucket starts; updates jumping over a bucket are dropped as a gap rather than closed partially.",
        )
        .build()
}

/// Keyless Hyperliquid perpetuals and spot market-data adapter.
pub struct HyperliquidAdapter {
    descriptor: VenueDescriptor,
    rest_base: String,
    ws_base: String,
    throttle: HistoryThrottle,
    rollover: RolloverStore,
    /// Bounded `spotMeta` coin -> pair label cache so `canonical_symbol("@<index>")`
    /// reproduces the human-readable description produced by discovery.
    spot_pairs: RwLock<HashMap<String, SpotPairInfo>>,
}

impl HyperliquidAdapter {
    /// Creates the adapter with Hyperliquid's production keyless endpoints.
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
    /// [HyperliquidAdapter::new].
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
            rollover: RolloverStore::new(),
            spot_pairs: RwLock::new(HashMap::new()),
        })
    }

    fn parse_candle_object(
        object: &serde_json::Map<String, Value>,
        expected_coin: &str,
        expected_interval: &str,
        context: &str,
    ) -> Result<RawBar, AdapterError> {
        let coin = value_str(field(object, "s", ID, context)?, ID, context)?;
        let interval = value_str(field(object, "i", ID, context)?, ID, context)?;
        if coin != expected_coin || interval != expected_interval {
            return Err(err(format!(
                "{context}: candle for coin '{coin}' interval '{interval}' does not match requested '{expected_coin}'/{expected_interval}"
            )));
        }
        let time = value_i64(field(object, "t", ID, context)?, ID, context)?;
        let open = value_f64(field(object, "o", ID, context)?, ID, context)?;
        let high = value_f64(field(object, "h", ID, context)?, ID, context)?;
        let low = value_f64(field(object, "l", ID, context)?, ID, context)?;
        let close = value_f64(field(object, "c", ID, context)?, ID, context)?;
        let volume = value_f64(field(object, "v", ID, context)?, ID, context)?;
        raw_bar_from_fields(
            time,
            [open, high, low, close, volume],
            BarStatus::Closed,
            ID,
            context,
        )
    }

    fn info_post(&self, body: Value, context: &str) -> Result<HttpRequest, AdapterError> {
        let url = endpoint_url(format!("{}/info", self.rest_base), ID, context)?;
        let body = serde_json::to_vec(&body)
            .map_err(|error| err(format!("failed to encode {context} request body: {error}")))?;
        Ok(symbols_post(url, body, MAX_SYMBOLS_PAGE_BYTES))
    }

    fn spot_symbol(&self, coin: &str) -> Option<CanonicalSymbol> {
        let cached = self
            .spot_pairs
            .read()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(coin)
            .cloned();
        let (display_name, base, quote) = match cached {
            Some(info) => (info.display_name, info.base, info.quote),
            None => match coin.split_once('/') {
                Some((base, quote)) => (coin.to_owned(), base.to_owned(), quote.to_owned()),
                None => (coin.to_owned(), String::new(), String::new()),
            },
        };
        let description = spaced_pair_description(&display_name);
        CanonicalSymbol::new_with_metadata(
            VENUE,
            coin,
            coin,
            display_name,
            base,
            quote,
            description,
            MarketType::Spot,
        )
        .ok()
    }

    fn remember_spot_pair(&self, coin: &str, display_name: &str, base: &str, quote: &str) {
        let mut pairs = self
            .spot_pairs
            .write()
            .unwrap_or_else(|poison| poison.into_inner());
        if pairs.len() >= MAX_SPOT_PAIRS || pairs.contains_key(coin) {
            return;
        }
        pairs.insert(
            coin.to_owned(),
            SpotPairInfo {
                display_name: display_name.to_owned(),
                base: base.to_owned(),
                quote: quote.to_owned(),
            },
        );
    }

    /// Builds the bounded `POST /info {"type":"spotMeta"}` instrument-list request.
    pub fn spot_symbols_request(&self) -> Option<HttpRequest> {
        self.info_post(json!({"type": "spotMeta"}), "spotMeta").ok()
    }

    /// Parses one `spotMeta` response into canonical spot symbols and caches their pair labels.
    ///
    /// Non-canonical pairs use `@<index>` as both canonical and venue coin; their
    /// `<BASE>/<QUOTE>` display name is resolved from the `tokens` array. Canonical
    /// pairs such as `PURR/USDC` keep their pair name as the coin.
    ///
    /// # Errors
    ///
    /// Returns an adapter error for malformed or oversized payloads.
    pub fn parse_spot_symbols(&self, body: &[u8]) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let value = parse_json_limited(body, ID, "spotMeta", MAX_SYMBOLS_PAGE_BYTES)?;
        let object = as_object(&value, ID, "spotMeta")?;
        let tokens = as_array(
            field(object, "tokens", ID, "spotMeta")?,
            ID,
            "spotMeta tokens",
        )?;
        // The tokens array is sparse: its index field (not array position) is referenced by
        // universe[].tokens. Malformed, negative, oversized or duplicate entries are ignored.
        let mut token_by_index: HashMap<usize, String> = HashMap::with_capacity(tokens.len());
        for row in tokens {
            let Ok(entry) = as_object(row, ID, "spotMeta token") else {
                continue;
            };
            let Some(name) = entry.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Some(index) = entry
                .get("index")
                .and_then(Value::as_i64)
                .and_then(|index| usize::try_from(index).ok())
            else {
                continue;
            };
            if token_by_index.len() >= MAX_SPOT_PAIRS || !has_valid_identifier_characters(name, &[])
            {
                continue;
            }
            token_by_index
                .entry(index)
                .or_insert_with(|| name.to_owned());
        }
        let universe = as_array(
            field(object, "universe", ID, "spotMeta")?,
            ID,
            "spotMeta universe",
        )?;
        let mut candidates = Vec::with_capacity(universe.len());
        for row in universe {
            let entry = as_object(row, ID, "spotMeta asset")?;
            let coin = value_str(
                field(entry, "name", ID, "spotMeta asset")?,
                ID,
                "spotMeta name",
            )?;
            if !is_spot_coin(coin) {
                continue;
            }
            let (display_name, base, quote) = if let Some((base, quote)) = coin.split_once('/') {
                (coin.to_owned(), base.to_owned(), quote.to_owned())
            } else {
                let Ok(pair_tokens) = as_array(
                    entry.get("tokens").unwrap_or(&Value::Null),
                    ID,
                    "spotMeta pair tokens",
                ) else {
                    continue;
                };
                let lookup = |token: Option<&Value>| {
                    token
                        .and_then(Value::as_i64)
                        .and_then(|index| usize::try_from(index).ok())
                        .and_then(|index| token_by_index.get(&index))
                };
                let (Some(base_name), Some(quote_name)) =
                    (lookup(pair_tokens.first()), lookup(pair_tokens.get(1)))
                else {
                    continue;
                };
                (
                    format!("{base_name}/{quote_name}"),
                    base_name.clone(),
                    quote_name.clone(),
                )
            };
            let description = spaced_pair_description(&display_name);
            let Ok(canonical) = CanonicalSymbol::new_with_metadata(
                VENUE,
                coin,
                coin,
                display_name.clone(),
                base.clone(),
                quote.clone(),
                description,
                MarketType::Spot,
            ) else {
                continue;
            };
            // Cache before finalize_symbols so canonical_symbol reproduces the same label.
            self.remember_spot_pair(coin, &display_name, &base, &quote);
            candidates.push(canonical);
        }
        Ok(finalize_symbols(self, candidates))
    }

    /// Fetches the complete tradable catalog from both `meta` (perpetuals) and
    /// `spotMeta` (spot pairs), returning full-identity canonical symbols.
    ///
    /// The trait's default `fetch_symbols` stays perps-only for compatibility with existing
    /// shared discovery tests; production symbol catalogs use this method to list both markets.
    ///
    /// # Errors
    ///
    /// Returns an adapter error on cancellation, HTTP failure, throttling or malformed payloads.
    /// Fetches the perpetual universe from `meta` only (no spot fan-out).
    fn fetch_perp_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let Some(request) = self.symbols_request() else {
            return Err(err("symbol discovery is not supported"));
        };
        let response = send_symbols_request(self, client, &request, cancel, "symbol discovery")?;
        Ok(finalize_symbols(self, self.parse_symbols(&response.body)?))
    }

    /// Fetches both perpetual (`meta`) and spot (`spotMeta`) instruments.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when discovery is cancelled, throttled out, or a payload is
    /// malformed.
    pub fn fetch_all_markets_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let mut candidates = self.fetch_perp_symbols(client, cancel)?;
        let request = self
            .spot_symbols_request()
            .ok_or_else(|| err("spotMeta request is unavailable"))?;
        let response =
            send_symbols_request(self, client, &request, cancel, "spot symbol discovery")?;
        candidates.extend(self.parse_spot_symbols(&response.body)?);
        Ok(finalize_symbols(self, candidates))
    }
}

/// Marks a Hyperliquid universe symbol as a perpetual with a `<NAME> Perpetual` description.
fn perpetual_metadata(symbol: CanonicalSymbol) -> CanonicalSymbol {
    let description = format!("{} Perpetual", symbol.base());
    symbol.with_metadata(description, MarketType::Perpetual)
}

impl VenueAdapter for HyperliquidAdapter {
    fn descriptor(&self) -> &VenueDescriptor {
        &self.descriptor
    }

    fn default_symbols(&self) -> Vec<CanonicalSymbol> {
        // Offline defaults remain perpetuals; spot pairs are discovered from spotMeta live.
        default_symbols_from_table(VENUE, DEFAULT_SYMBOLS)
            .into_iter()
            .map(perpetual_metadata)
            .collect()
    }

    fn canonical_symbol(&self, input: &str) -> Option<CanonicalSymbol> {
        let trimmed = input.trim();
        if is_spot_coin(trimmed) {
            return self.spot_symbol(trimmed);
        }
        if let Some(found) = find_default_symbol(VENUE, DEFAULT_SYMBOLS, input) {
            return Some(perpetual_metadata(found));
        }
        if !has_valid_identifier_characters(trimmed, &['@', '-']) || trimmed.len() > 20 {
            return None;
        }
        Some(perpetual_metadata(CanonicalSymbol::builtin(
            VENUE, trimmed, trimmed, trimmed, trimmed, "USD",
        )))
    }

    fn canonical_instrument(
        &self,
        input: &str,
        market_type: MarketType,
        expiry: Option<Expiry>,
    ) -> Option<CanonicalSymbol> {
        // Hyperliquid offers no dated futures.
        if expiry.is_some() {
            return None;
        }
        let trimmed = input.trim();
        match market_type {
            MarketType::Spot if is_spot_coin(trimmed) => self
                .spot_symbol(trimmed)
                .filter(|symbol| symbol.market_type() == MarketType::Spot),
            // Pre-existing legacy spot keys (SeriesKey::new) refer to Hyperliquid perpetuals;
            // resolve_canonical rejects explicit Spot keys that resolve to a Perpetual.
            MarketType::Spot => self.canonical_symbol(input),
            MarketType::Perpetual => self
                .canonical_symbol(input)
                .filter(|symbol| symbol.market_type() == MarketType::Perpetual),
            MarketType::Future => None,
        }
    }

    fn fetch_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        if self.rest_base == REST_BASE {
            // Production Hyperliquid exposes perps (`meta`) and spot (`spotMeta`); discovery
            // returns both. Custom/mock endpoints keep legacy perps-only discovery.
            return self.fetch_all_markets_symbols(client, cancel);
        }
        self.fetch_perp_symbols(client, cancel)
    }

    fn symbols_request(&self) -> Option<HttpRequest> {
        self.info_post(json!({"type": "meta"}), "meta").ok()
    }

    fn parse_symbols(&self, body: &[u8]) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let value = parse_json_limited(body, ID, "meta", MAX_SYMBOLS_PAGE_BYTES)?;
        let object = as_object(&value, ID, "meta")?;
        let universe = as_array(field(object, "universe", ID, "meta")?, ID, "meta universe")?;
        let mut candidates = Vec::new();
        for row in universe {
            let entry = as_object(row, ID, "meta asset")?;
            let name = value_str(field(entry, "name", ID, "meta asset")?, ID, "meta name")?;
            let delisted = entry
                .get("isDelisted")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if delisted {
                continue;
            }
            if let Some(canonical) = self.canonical_symbol(name)
                && canonical.symbol() == name
            {
                candidates.push(canonical);
            }
        }
        Ok(finalize_symbols(self, candidates))
    }

    fn server_time_request(&self) -> Option<HttpRequest> {
        let url = endpoint_url(format!("{}/info", self.rest_base), ID, "time").ok()?;
        let body = serde_json::to_vec(&json!({"type": "time"})).ok()?;
        Some(server_time_post(url, body))
    }

    fn parse_server_time_response(&self, response: &HttpResponse) -> Result<i64, AdapterError> {
        // Live POST /info {"type":"time"} answers HTTP 422; only that expected status falls
        // back to the Date response header (whole-second resolution). A 2xx JSON body carrying
        // a millisecond timestamp (number, {time}, {serverTime} or {result}) is accepted so
        // mock servers and any future working time response can give finer resolution. Other
        // non-2xx statuses and malformed/unusable 2xx bodies are adapter errors.
        if (200..=299).contains(&response.status) {
            let value = parse_json_limited(
                &response.body,
                ID,
                "server time",
                MAX_SERVER_TIME_BODY_BYTES,
            )?;
            let candidate = match &value {
                Value::Number(number) => number.as_i64(),
                Value::Object(map) => ["time", "serverTime", "result"].iter().find_map(|key| {
                    map.get(*key)
                        .and_then(|field| value_i64(field, ID, "server time").ok())
                }),
                _ => None,
            };
            return match candidate {
                Some(millis) if millis > 0 => Ok(millis),
                _ => Err(err(format!(
                    "server time: response body has no positive millisecond time (HTTP status {})",
                    response.status
                ))),
            };
        }
        if response.status != 422 {
            return Err(err(format!(
                "server time: HTTP status {} with no usable time",
                response.status
            )));
        }
        let Some(date) = response.header("date") else {
            return Err(err(
                "server time: no usable time (HTTP status 422) and no Date header",
            ));
        };
        if let Some(millis) = parse_http_date_ms(date)
            && millis > 0
        {
            return Ok(millis);
        }
        Err(err(format!(
            "server time: unparseable Date header '{date}'"
        )))
    }

    fn max_history_bars(&self, _timeframe: Timeframe) -> usize {
        DEPTH_CAP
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
                "requested {limit} bars for {} but Hyperliquid returns at most the most recent {DEPTH_CAP} candles per interval",
                series
            )));
        }
        let count = page_base_count(limit, plan.base_timeframe, plan.target_timeframe, DEPTH_CAP);
        let duration = series
            .timeframe()
            .duration_ms()
            .ok_or_else(|| err("tick timeframes are not supported by candle history"))?;
        let end = end_time.unwrap_or_else(now_ms);
        let span = i64::try_from(count)
            .unwrap_or(i64::MAX)
            .saturating_mul(duration);
        let start = end.saturating_sub(span).max(0);
        let body = json!({
            "type": "candleSnapshot",
            "req": {
                "coin": plan.canonical.venue_symbol(),
                "interval": plan.support.venue_interval(),
                "startTime": start,
                "endTime": end
            }
        });
        let body = serde_json::to_vec(&body)
            .map_err(|error| err(format!("failed to encode request body: {error}")))?;
        let url: Url = endpoint_url(format!("{}/info", self.rest_base), ID, "info")?;
        Ok(history_post(url, body, ID))
    }

    fn parse_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        let plan = plan_series(self, series)?;
        let value = parse_json_value(body, ID, "candleSnapshot")?;
        let rows = as_array(&value, ID, "candleSnapshot")?;
        let mut bars = Vec::with_capacity(rows.len());
        for row in rows {
            let object = as_object(row, ID, "candleSnapshot")?;
            bars.push(Self::parse_candle_object(
                object,
                plan.canonical.venue_symbol(),
                plan.support.venue_interval(),
                "candleSnapshot",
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

    fn live_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        let plan = plan_series(self, series)?;
        let url = endpoint_url(self.ws_base.clone(), ID, "ws")?;
        let subscribe = json!({
            "method": "subscribe",
            "subscription": {
                "type": "candle",
                "coin": plan.canonical.venue_symbol(),
                "interval": plan.support.venue_interval()
            }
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
        match object.get("channel").and_then(Value::as_str) {
            Some("candle") => {}
            Some("error") => {
                let detail = object
                    .get("data")
                    .map(Value::to_string)
                    .unwrap_or_else(|| "unknown error".to_owned());
                return Err(err(format!("Hyperliquid error frame: {detail}")));
            }
            Some(_) => return Ok(Vec::new()),
            None => return Err(err("ws frame is missing a channel")),
        }
        let data = field(object, "data", ID, "ws candle")?;
        let data = as_object(data, ID, "ws candle")?;
        let coin = value_str(field(data, "s", ID, "ws candle")?, ID, "ws candle coin")?;
        let interval = value_str(field(data, "i", ID, "ws candle")?, ID, "ws candle interval")?;
        if coin != plan.canonical.venue_symbol() || interval != plan.support.venue_interval() {
            return Ok(Vec::new());
        }
        let raw = Self::parse_candle_object(
            data,
            plan.canonical.venue_symbol(),
            plan.support.venue_interval(),
            "ws candle",
        )?;
        let outcome = self
            .rollover
            .update(series, plan.target_timeframe, raw, ID)?;
        Ok(outcome_to_updates(series, outcome))
    }

    fn keepalive_message(&self) -> Option<&'static str> {
        Some(KEEPALIVE_TEXT)
    }

    fn trade_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        let canonical = plan_trade_series(self, series)?;
        let url = endpoint_url(self.ws_base.clone(), ID, "trade ws")?;
        let subscribe = json!({
            "method": "subscribe",
            "subscription": {
                "type": "trades",
                "coin": canonical.venue_symbol()
            }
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
        match object.get("channel").and_then(Value::as_str) {
            Some("trades") => {}
            Some("error") => {
                let detail = object
                    .get("data")
                    .map(Value::to_string)
                    .unwrap_or_else(|| "unknown error".to_owned());
                return Err(err(format!("Hyperliquid error frame: {detail}")));
            }
            Some(_) => return Ok(Vec::new()),
            None => return Err(err("ws trade frame is missing a channel")),
        }
        let data = as_array(field(object, "data", ID, "ws trade")?, ID, "ws trade data")?;
        let mut trades = Vec::with_capacity(data.len());
        for item in data {
            let entry = as_object(item, ID, "ws trade item")?;
            let coin = value_str(
                field(entry, "coin", ID, "ws trade item")?,
                ID,
                "ws trade coin",
            )?;
            if coin != canonical.venue_symbol() {
                continue;
            }
            let side = value_str(
                field(entry, "side", ID, "ws trade item")?,
                ID,
                "ws trade side",
            )?;
            let side = match side {
                "B" | "buy" | "Buy" => TradeSide::Buy,
                "A" | "sell" | "Sell" => TradeSide::Sell,
                other => {
                    return Err(err(format!(
                        "unexpected Hyperliquid trade side '{other}' (expected B or A)"
                    )));
                }
            };
            let price = value_f64(field(entry, "px", ID, "ws trade item")?, ID, "ws trade px")?;
            let quantity = value_f64(field(entry, "sz", ID, "ws trade item")?, ID, "ws trade sz")?;
            let time = value_i64(
                field(entry, "time", ID, "ws trade item")?,
                ID,
                "ws trade time",
            )?;
            let id = value_i64(
                field(entry, "tid", ID, "ws trade item")?,
                ID,
                "ws trade tid",
            )?
            .to_string();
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::MAX_HISTORY_BODY_BYTES;

    const T0: i64 = 1_767_225_600_000;
    const MINUTE: i64 = 60_000;

    fn adapter() -> HyperliquidAdapter {
        HyperliquidAdapter::new().expect("hyperliquid adapter")
    }

    fn key(timeframe: Timeframe) -> SeriesKey {
        SeriesKey::new("HYPERLIQUID", "BTC", timeframe).expect("series")
    }

    fn history_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/hyperliquid/history.json")
    }

    fn ws_kline_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/hyperliquid/ws_kline.json")
    }

    fn ws_trade_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/hyperliquid/ws_trade.json")
    }

    fn candle_message(time: i64, close: &str) -> String {
        json!({
            "channel": "candle",
            "data": {
                "t": time,
                "T": time + MINUTE - 1,
                "s": "BTC",
                "i": "1m",
                "o": "109.0",
                "c": close,
                "h": "112.0",
                "l": "107.5",
                "v": "20.0",
                "n": 7
            }
        })
        .to_string()
    }

    #[test]
    fn history_fixture_parses_candle_objects() {
        let updates = adapter()
            .parse_history(&key(Timeframe::M1), history_fixture().as_bytes())
            .expect("parse");
        assert_eq!(updates.len(), 10);
        for (index, update) in updates.iter().enumerate() {
            match update {
                BarUpdate::Closed(series, bar) => {
                    assert_eq!(series.venue(), "HYPERLIQUID");
                    assert_eq!(series.symbol(), "BTC");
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
    fn ws_candles_roll_over_and_drop_gaps() {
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
            .handle_ws_message(&series, &candle_message(T0 + 9 * MINUTE, "110.25"))
            .expect("same bucket");
        assert_eq!(same.len(), 1);
        assert!(matches!(&same[0], BarUpdate::Forming(_, bar) if bar.close() == 110.25));

        let next = adapter
            .handle_ws_message(&series, &candle_message(T0 + 10 * MINUTE, "111.0"))
            .expect("next bucket");
        assert_eq!(next.len(), 2);
        match &next[0] {
            BarUpdate::Closed(_, bar) => {
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert_eq!(bar.close(), 110.25);
                assert_eq!(bar.high(), 112.0);
            }
            other => panic!("expected closed, got {other:?}"),
        }
        assert!(matches!(&next[1], BarUpdate::Forming(_, bar) if bar.time() == T0 + 10 * MINUTE));

        // Jumping two buckets drops the previous partially observed bucket.
        let gap = adapter
            .handle_ws_message(&series, &candle_message(T0 + 12 * MINUTE, "111.5"))
            .expect("gap");
        assert_eq!(gap.len(), 1);
        assert!(matches!(&gap[0], BarUpdate::Forming(_, bar) if bar.time() == T0 + 12 * MINUTE));

        let stale = adapter
            .handle_ws_message(&series, &candle_message(T0 + 9 * MINUTE, "109.0"))
            .expect("stale");
        assert!(stale.is_empty());
    }

    #[test]
    fn ws_ack_trade_and_error_frames() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        assert!(adapter
            .handle_ws_message(
                &series,
                r#"{"channel":"subscriptionResponse","data":{"method":"subscribe","subscription":{"type":"candle","interval":"1m","coin":"BTC"}}}"#
            )
            .expect("ack")
            .is_empty());
        assert!(
            adapter
                .handle_ws_message(&series, ws_trade_fixture())
                .expect("trade")
                .is_empty()
        );
        assert!(
            adapter
                .handle_ws_message(&series, r#"{"channel":"error","data":"bad subscription"}"#)
                .is_err()
        );
        assert!(adapter.keepalive_message().is_some());
    }

    #[test]
    fn ws_other_coin_or_interval_is_ignored() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        let other_coin = r#"{"channel":"candle","data":{"t":1,"s":"ETH","i":"1m","o":"1","c":"1","h":"2","l":"0.5","v":"1"}}"#;
        assert!(
            adapter
                .handle_ws_message(&series, other_coin)
                .expect("other coin")
                .is_empty()
        );
        let other_interval = r#"{"channel":"candle","data":{"t":1,"s":"BTC","i":"5m","o":"1","c":"1","h":"2","l":"0.5","v":"1"}}"#;
        assert!(
            adapter
                .handle_ws_message(&series, other_interval)
                .expect("other interval")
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
            b"[1]",
            b"[{}]",
            br#"[{"t":1,"s":"BTC","i":"1m","o":"1","h":"2","l":"0.5","c":"1"}]"#,
            br#"[{"t":1,"s":"BTC","i":"1m","o":"1","h":"0.5","l":"2","c":"1","v":"1"}]"#,
            br#"[{"t":1,"s":"ETH","i":"1m","o":"1","h":"2","l":"0.5","c":"1","v":"1"}]"#,
        ] {
            assert!(adapter.parse_history(&series, body).is_err(), "{body:?}");
        }
        let huge = vec![b' '; MAX_HISTORY_BODY_BYTES + 1];
        assert!(adapter.parse_history(&series, &huge).is_err());
        for message in [
            "",
            "not json",
            "{}",
            r#"{"channel":"candle"}"#,
            r#"{"channel":"candle","data":{}}"#,
            r#"{"channel":"candle","data":{"s":"BTC","i":"1m","t":"bad","o":"1","c":"1","h":"2","l":"0.5","v":"1"}}"#,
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
        let btc = adapter.canonical_symbol("btc").expect("default");
        assert_eq!(btc.symbol(), "BTC");
        assert_eq!(btc.venue(), "HYPERLIQUID");
        assert_eq!(btc.display_name(), "BTC-PERP");
        let generic = adapter.canonical_symbol("kPEPE").expect("generic");
        assert_eq!(generic.symbol(), "kPEPE");
        assert_eq!(generic.venue_symbol(), "kPEPE");
        assert!(adapter.canonical_symbol("bad coin").is_none());

        let custom =
            HyperliquidAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9/ws")
                .expect("endpoints");
        let request = custom
            .history_request(&key(Timeframe::M1), 5, Some(T0 + 1_000_000))
            .expect("request");
        assert_eq!(request.url().to_string(), "http://127.0.0.1:9/info");
        assert_eq!(request.method(), ochart_net::HttpMethod::Post);
        assert_eq!(
            request.headers(),
            &[("Content-Type".to_owned(), "application/json".to_owned())]
        );
        let body: Value = serde_json::from_slice(request.body().expect("body")).expect("json");
        assert_eq!(body["type"], "candleSnapshot");
        assert_eq!(body["req"]["coin"], "BTC");
        assert_eq!(body["req"]["interval"], "1m");
        assert_eq!(body["req"]["endTime"], T0 + 1_000_000);
        assert_eq!(body["req"]["startTime"], T0 + 1_000_000 - 6 * MINUTE);
        let latest = custom
            .history_request(&key(Timeframe::H1), 2, None)
            .expect("latest");
        let body: Value = serde_json::from_slice(latest.body().expect("body")).expect("json");
        assert_eq!(body["req"]["interval"], "1h");
        assert!(body["req"]["startTime"].as_i64().expect("start") > 0);

        assert!(
            custom
                .history_request(&key(Timeframe::M1), 5_001, None)
                .is_err()
        );
        assert!(
            custom
                .history_request(&key(Timeframe::M1), 5_000, None)
                .is_ok()
        );
        assert!(
            custom
                .history_request(&key(Timeframe::M1), 0, None)
                .is_err()
        );
        assert_eq!(custom.max_history_bars(Timeframe::W1), 5_000);

        let subscription = custom.live_subscription(&key(Timeframe::W1)).expect("ws");
        assert_eq!(subscription.ws_url.to_string(), "ws://127.0.0.1:9/ws");
        assert_eq!(
            subscription.subscribe_messages,
            vec![
                r#"{"method":"subscribe","subscription":{"coin":"BTC","interval":"1w","type":"candle"}}"#
            ]
        );
        assert_eq!(subscription.keepalive_interval_ms, Some(50_000));
    }

    #[test]
    fn trade_feed_is_stream_only_and_parses_ws_trade_fixture() {
        let adapter =
            HyperliquidAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9/ws")
                .expect("endpoints");
        let series = key(Timeframe::Ticks(10));
        adapter.validate_series(&series).expect("tick series");
        assert_eq!(
            adapter.descriptor().trade_history(),
            TradeHistorySupport::StreamOnly
        );
        assert!(adapter.descriptor().supports_trades());
        assert!(!adapter.descriptor().trade_history().supports_history());
        let sub = adapter.trade_subscription(&series).expect("trade sub");
        assert_eq!(sub.ws_url.to_string(), "ws://127.0.0.1:9/ws");
        assert_eq!(
            sub.subscribe_messages,
            vec![
                json!({
                    "method": "subscribe",
                    "subscription": {"type": "trades", "coin": "BTC"}
                })
                .to_string()
            ]
        );
        let trades = adapter
            .parse_ws_trades(&series, ws_trade_fixture())
            .expect("ws trades");
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].time(), 1_767_226_141_000);
        assert_eq!(trades[0].price(), 109.5);
        assert_eq!(trades[0].quantity(), 0.1);
        assert_eq!(trades[0].side(), Some(TradeSide::Buy));
        assert_eq!(trades[0].id(), Some("1"));
        let error = adapter
            .trade_history_request(&series, 10, None)
            .expect_err("stream only");
        assert!(
            error.message().contains("no public REST trade history"),
            "{}",
            error.message()
        );
        let other_coin = ws_trade_fixture().replace("\"BTC\"", "\"ETH\"");
        assert!(
            adapter
                .parse_ws_trades(&series, &other_coin)
                .expect("other coin")
                .is_empty()
        );
        assert!(
            adapter
                .parse_ws_trades(&series, r#"{"channel":"error","data":"bad"}"#)
                .is_err()
        );
    }
}
