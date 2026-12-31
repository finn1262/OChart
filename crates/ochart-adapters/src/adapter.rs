//! Venue adapter contract and the wave-1 adapter registry.

use std::sync::Arc;

use ochart_core::{
    BarUpdate, Expiry, MarketType, SeriesKey, SessionCalendar, Time, Timeframe, Trade,
};
use ochart_net::{CancelToken, HttpClient, HttpRequest, HttpResponse};
use ochart_sdk::AdapterError;

use crate::binance::BinanceAdapter;
use crate::bybit::BybitAdapter;
use crate::coinbase::CoinbaseAdapter;
use crate::deribit::DeribitAdapter;
use crate::descriptor::{IntervalSupport, VenueDescriptor};
use crate::discovery::send_symbols_request;
use crate::history::fetch_trade_history as fetch_trade_history_shared;
use crate::hyperliquid::HyperliquidAdapter;
use crate::kraken::KrakenAdapter;
use crate::okx::OkxAdapter;
use crate::subscription::LiveSubscription;
use crate::symbol::CanonicalSymbol;

/// Resolved symbol and timeframe plan for one validated series request.
#[derive(Debug, Clone)]
pub(crate) struct SeriesPlan {
    pub canonical: CanonicalSymbol,
    pub support: IntervalSupport,
    pub base_timeframe: Timeframe,
    pub target_timeframe: Timeframe,
}

/// Resolves canonical identity for `series` using the adapter's instrument mapping and checks
/// that the resolved market type and expiry agree with the requested key.
///
/// Legacy [`SeriesKey::new`] keys (Spot/None) remain accepted for adapters whose
/// `canonical_symbol` predates market-aware identity, provided the resolved instrument has no
/// expiry. Explicit [`SeriesKey::for_market`] keys always require an exact identity match.
fn resolve_canonical<A: VenueAdapter + ?Sized>(
    adapter: &A,
    series: &SeriesKey,
) -> Result<CanonicalSymbol, AdapterError> {
    let descriptor = adapter.descriptor();
    let canonical = adapter
        .canonical_instrument(series.symbol(), series.market_type(), series.expiry())
        .ok_or_else(|| {
            AdapterError::new(format!(
                "{}: unsupported symbol '{}' for {} market{}",
                descriptor.id(),
                series.symbol(),
                series.market_type().id(),
                series
                    .expiry()
                    .map_or_else(String::new, |expiry| format!(" expiring {expiry}"))
            ))
        })?;
    if canonical.symbol() != series.symbol() {
        return Err(AdapterError::new(format!(
            "{}: symbol '{}' is not canonical; use '{}'",
            descriptor.id(),
            series.symbol(),
            canonical.symbol()
        )));
    }
    let legacy_compatible = !series.has_explicit_market()
        && series.market_type() == MarketType::Spot
        && series.expiry().is_none()
        && canonical.expiry().is_none();
    if canonical.expiry() != series.expiry()
        || (canonical.market_type() != series.market_type() && !legacy_compatible)
    {
        return Err(AdapterError::new(format!(
            "{}: resolved identity for '{}' ({} {}) does not match requested ({} {})",
            descriptor.id(),
            series.symbol(),
            canonical.market_type().id(),
            canonical
                .expiry()
                .map_or_else(|| "none".to_owned(), |expiry| expiry.to_string()),
            series.market_type().id(),
            series
                .expiry()
                .map_or_else(|| "none".to_owned(), |expiry| expiry.to_string())
        )));
    }
    Ok(canonical)
}

/// Rejects dated futures whose UTC expiry date is already in the past.
///
/// Called by the shared series planners used for live WebSocket subscriptions, so expired
/// contracts produce an explicit error instead of a dead subscription.
fn reject_expired_live(adapter: &str, series: &SeriesKey, now: Time) -> Result<(), AdapterError> {
    if let Some(expiry) = series.expiry()
        && expiry.is_expired_at(now)
    {
        return Err(AdapterError::new(format!(
            "{adapter}: dated future '{}' expired on {expiry}; live subscriptions reject expired contracts",
            series.symbol()
        )));
    }
    Ok(())
}
/// Validates a trade-derived series (second, tick or range) against an adapter's trade feed
/// and resolves its canonical symbol.
pub(crate) fn plan_trade_series<A: VenueAdapter + ?Sized>(
    adapter: &A,
    series: &SeriesKey,
) -> Result<CanonicalSymbol, AdapterError> {
    let descriptor = adapter.descriptor();
    if series.venue() != descriptor.venue_code() {
        return Err(AdapterError::new(format!(
            "{}: series venue '{}' does not belong to this adapter (expected '{}')",
            descriptor.id(),
            series.venue(),
            descriptor.venue_code()
        )));
    }
    reject_expired_live(descriptor.id(), series, crate::parse::now_ms())?;
    let canonical = resolve_canonical(adapter, series)?;
    let timeframe = series.timeframe();
    if !(timeframe.is_tick() || timeframe.is_range() || timeframe.is_seconds()) {
        return Err(AdapterError::new(format!(
            "{}: trade feeds are requested with tick timeframes (for example 10T), not {}",
            descriptor.id(),
            timeframe.code()
        )));
    }
    if let Some(tick_count) = timeframe.tick_count()
        && !(ochart_core::MIN_TICKS_PER_BAR..=ochart_core::MAX_TICKS_PER_BAR).contains(&tick_count)
    {
        return Err(AdapterError::new(format!(
            "{}: tick bar size must be between {} and {} trades (got {tick_count})",
            descriptor.id(),
            ochart_core::MIN_TICKS_PER_BAR,
            ochart_core::MAX_TICKS_PER_BAR
        )));
    }
    if let Some(range_count) = timeframe.range_count()
        && !(ochart_core::MIN_RANGES_PER_BAR..=ochart_core::MAX_RANGES_PER_BAR)
            .contains(&range_count)
    {
        return Err(AdapterError::new(format!(
            "{}: range bar size must be between {} and {} minimum ticks (got {range_count})",
            descriptor.id(),
            ochart_core::MIN_RANGES_PER_BAR,
            ochart_core::MAX_RANGES_PER_BAR
        )));
    }
    if !descriptor.supports_trades() {
        return Err(AdapterError::new(format!(
            "{}: {} timeframe {} is unavailable because this venue has no public trade feed ({})",
            descriptor.id(),
            if timeframe.is_seconds() {
                "second"
            } else if timeframe.is_range() {
                "range"
            } else {
                "tick"
            },
            timeframe.code(),
            descriptor.trade_history_note()
        )));
    }
    Ok(canonical)
}

/// Validates a trade-derived range or second series against an adapter's trade feed.
///
/// Unlike [`plan_trade_series`], this accepts non-tick trade-defined intervals so the UI can
/// report honest capability without confusing them with the raw-trade REST/WebSocket endpoints.
pub(crate) fn plan_trade_capability<A: VenueAdapter + ?Sized>(
    adapter: &A,
    series: &SeriesKey,
) -> Result<CanonicalSymbol, AdapterError> {
    let descriptor = adapter.descriptor();
    if series.venue() != descriptor.venue_code() {
        return Err(AdapterError::new(format!(
            "{}: series venue '{}' does not belong to this adapter (expected '{}')",
            descriptor.id(),
            series.venue(),
            descriptor.venue_code()
        )));
    }
    let canonical = resolve_canonical(adapter, series)?;
    let timeframe = series.timeframe();
    if timeframe.is_range() {
        let count = timeframe.range_count().unwrap_or(0);
        if !(ochart_core::MIN_RANGES_PER_BAR..=ochart_core::MAX_RANGES_PER_BAR).contains(&count) {
            return Err(AdapterError::new(format!(
                "{}: range bar size must be between {} and {} minimum ticks (got {count})",
                descriptor.id(),
                ochart_core::MIN_RANGES_PER_BAR,
                ochart_core::MAX_RANGES_PER_BAR
            )));
        }
    }
    if !descriptor.supports_trades() {
        return Err(AdapterError::new(format!(
            "{}: {} timeframe {} is unavailable because this venue has no public trade feed ({})",
            descriptor.id(),
            if timeframe.is_range() {
                "range"
            } else {
                "second"
            },
            timeframe.code(),
            descriptor.trade_history_note()
        )));
    }
    Ok(canonical)
}

/// Validates a series against an adapter and resolves its mapping.
pub(crate) fn plan_series<A: VenueAdapter + ?Sized>(
    adapter: &A,
    series: &SeriesKey,
) -> Result<SeriesPlan, AdapterError> {
    let descriptor = adapter.descriptor();
    if series.timeframe().is_trade_defined() {
        return Err(AdapterError::new(format!(
            "{}: timeframe {} is a trade-defined interval, not a candle interval; use trade_subscription, parse_ws_trades and fetch_trade_history",
            descriptor.id(),
            series.timeframe().code()
        )));
    }
    if series.venue() != descriptor.venue_code() {
        return Err(AdapterError::new(format!(
            "{}: series venue '{}' does not belong to this adapter (expected '{}')",
            descriptor.id(),
            series.venue(),
            descriptor.venue_code()
        )));
    }
    reject_expired_live(descriptor.id(), series, crate::parse::now_ms())?;
    let canonical = resolve_canonical(adapter, series)?;
    let support = descriptor
        .interval(series.timeframe())
        .cloned()
        .or_else(|| descriptor.derived_interval(series.timeframe()))
        .ok_or_else(|| {
            AdapterError::new(format!(
                "{}: timeframe {} is not supported",
                descriptor.id(),
                series.timeframe().code()
            ))
        })?;
    let base_timeframe = support.base_timeframe();
    Ok(SeriesPlan {
        canonical,
        support,
        base_timeframe,
        target_timeframe: series.timeframe(),
    })
}

/// Computes the maximum fetchable target bars for a base-bar budget.
pub(crate) fn history_cap_for(base_cap: usize, base_tf: Timeframe, target_tf: Timeframe) -> usize {
    let (Some(base_ms), Some(target_ms)) = (base_tf.duration_ms(), target_tf.duration_ms()) else {
        return 0;
    };
    if base_ms <= 0 || target_ms < base_ms {
        return 0;
    }
    let ratio = usize::try_from(target_ms / base_ms).unwrap_or(usize::MAX);
    base_cap.checked_div(ratio).unwrap_or(0).max(1)
}

/// Contract implemented by every keyless public venue adapter.
///
/// Adapters are stateless for history and stateful only for live updates whose venue has no
/// closed flag or builds bars from trades. All network access goes through ochart-net; all
/// payloads are untrusted and validated before bars are emitted.
///
/// # Compatibility
///
/// This is contract version 1 of the OChart adapter layer. Adding defaulted methods is
/// non-breaking; changing existing signatures needs a compatibility note.
pub trait VenueAdapter: Send + Sync {
    /// Static metadata, capability flags, terms and attribution for the venue.
    fn descriptor(&self) -> &VenueDescriptor;

    /// Built-in symbol list shown by symbol search.
    fn default_symbols(&self) -> Vec<CanonicalSymbol>;

    /// Maps user input or a canonical symbol to a validated symbol, when supported by the venue.
    fn canonical_symbol(&self, input: &str) -> Option<CanonicalSymbol>;

    /// Resolves canonical instrument metadata for a requested market identity.
    ///
    /// The default implementation uses [VenueAdapter::canonical_symbol] and requires the
    /// resolved market type and expiry to agree with the request. Legacy spot requests
    /// (`MarketType::Spot`, `expiry = None`) additionally accept an adapter's pre-existing
    /// market-unaware mapping when the resolved instrument has no expiry. Adapters that list
    /// multiple market types override this method so spot and derivative instruments with
    /// identical tickers resolve distinctly.
    fn canonical_instrument(
        &self,
        input: &str,
        market_type: MarketType,
        expiry: Option<Expiry>,
    ) -> Option<CanonicalSymbol> {
        let canonical = self.canonical_symbol(input)?;
        let matches_identity =
            canonical.market_type() == market_type && canonical.expiry() == expiry;
        let legacy_spot =
            market_type == MarketType::Spot && expiry.is_none() && canonical.expiry().is_none();
        (matches_identity || legacy_spot).then_some(canonical)
    }

    /// Validates a series for live subscription, rejecting dated futures past their expiry.
    ///
    /// # Errors
    ///
    /// Returns an adapter error for unsupported series or an expired contract.
    fn validate_live_series(&self, series: &SeriesKey) -> Result<(), AdapterError> {
        self.validate_series(series)?;
        reject_expired_live(self.descriptor().id(), series, crate::parse::now_ms())
    }

    /// Searches the default symbols (and accepts a valid generic symbol when nothing matches).
    fn search_symbols(&self, query: &str, limit: usize) -> Vec<CanonicalSymbol> {
        if limit == 0 {
            return Vec::new();
        }
        let needle = query.trim().to_ascii_lowercase();
        let mut matches: Vec<CanonicalSymbol> = self
            .default_symbols()
            .into_iter()
            .filter(|symbol| {
                needle.is_empty()
                    || symbol.symbol().to_ascii_lowercase().contains(&needle)
                    || symbol.display_name().to_ascii_lowercase().contains(&needle)
                    || symbol.base().to_ascii_lowercase().contains(&needle)
            })
            .collect();
        if matches.is_empty()
            && let Some(symbol) = self.canonical_symbol(query)
        {
            matches.push(symbol);
        }
        matches.truncate(limit);
        matches
    }

    /// Validates that a series belongs to this adapter with a canonical symbol and mapped timeframe.
    ///
    /// Tick timeframes (1T, 10T, custom <N>T) are validated against the venue's trade feed
    /// instead of the candle interval map and are rejected when the descriptor declares no
    /// trade feed.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when the venue, symbol or timeframe is not supported.
    fn validate_series(&self, series: &SeriesKey) -> Result<(), AdapterError> {
        let timeframe = series.timeframe();
        if timeframe.is_tick() {
            return plan_trade_series(self, series).map(|_| ());
        }
        if timeframe.is_range() || timeframe.is_seconds() {
            // Second candles are candle-derived when the venue maps them explicitly; otherwise
            // seconds and all range bars require a raw trade feed. No bars are synthesized.
            if !timeframe.is_range() && self.descriptor().derived_interval(timeframe).is_some() {
                return plan_series(self, series).map(|_| ());
            }
            return plan_trade_capability(self, series).map(|_| ());
        }
        plan_series(self, series).map(|_| ())
    }

    /// Exchange session calendar used to align derived candle boundaries.
    ///
    /// Defaults to the descriptor's calendar; all wave-1 crypto venues are 24/7 and keep
    /// stored timestamps as UTC epoch ms while aligning daily/weekly/monthly boundaries to
    /// the venue's observed session open and week-start weekday.
    fn session_calendar(&self) -> SessionCalendar {
        self.descriptor().session_calendar()
    }

    /// Hard cap on closed bars fetch_history accepts for a timeframe.
    ///
    /// Derived timeframes divide the base-bar budget by the aggregation ratio. Venues with
    /// shallow history windows report their real depth cap (for example 720 for Kraken and
    /// 5,000 for Hyperliquid) instead of silently truncating.
    fn max_history_bars(&self, timeframe: Timeframe) -> usize;

    /// Whether more history can be paged backwards with an earlier end time.
    fn history_paginates(&self) -> bool {
        true
    }

    /// Builds one bounded REST request for up to limit target bars ending at end_time.
    ///
    /// When end_time is None the request targets the latest available bars (the current
    /// UTC time is used where the venue requires an explicit window boundary).
    ///
    /// # Errors
    ///
    /// Returns an adapter error for unsupported series, zero or over-limit counts, or an
    /// invalid endpoint.
    fn history_request(
        &self,
        series: &SeriesKey,
        limit: usize,
        end_time: Option<Time>,
    ) -> Result<HttpRequest, AdapterError>;

    /// Parses one history response body into chronological bar updates for the series.
    ///
    /// Closed bars are emitted in ascending order before any forming update. The returned
    /// updates are tagged with the requested series key.
    ///
    /// # Errors
    ///
    /// Returns an adapter error for malformed, oversized or venue-error payloads.
    fn parse_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<BarUpdate>, AdapterError>;

    /// Builds the live WebSocket subscription for one series.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when the series or its live interval is unsupported.
    fn live_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError>;

    /// Parses one WebSocket text message and returns any bar updates it carries.
    ///
    /// Unrelated channels, subscription acknowledgements and heartbeats return an empty
    /// vector. Malformed messages produce an adapter error.
    ///
    /// # Errors
    ///
    /// Returns an adapter error for malformed or invalid payloads and for venue error frames.
    fn handle_ws_message(
        &self,
        series: &SeriesKey,
        message: &str,
    ) -> Result<Vec<BarUpdate>, AdapterError>;

    /// Optional client keepalive text sent at the subscription interval when the socket is idle.
    fn keepalive_message(&self) -> Option<&'static str> {
        None
    }

    /// Builds the first REST request used to discover the venue's tradable instruments.
    ///
    /// Venues that paginate with a cursor override [VenueAdapter::fetch_symbols] to follow
    /// their cursor field. Returns None for adapters without a symbol-discovery endpoint
    /// (for example the synthetic placeholder); the default is None.
    fn symbols_request(&self) -> Option<HttpRequest> {
        None
    }

    /// Parses one instrument-list response body into canonical symbols.
    ///
    /// Implementations apply the venue's documented tradable scope (status, instrument kind,
    /// quote allowlist or pair rules), drop untradable or unmappable entries and return
    /// symbols sorted by canonical symbol and deduplicated. Every returned symbol satisfies
    /// the discovery contract: it round-trips through [VenueAdapter::canonical_symbol],
    /// validates for every mapped timeframe with [VenueAdapter::validate_series],
    /// [VenueAdapter::history_request] builds a request for it and, when the venue supports
    /// live data, [VenueAdapter::live_subscription] builds a subscription for it.
    ///
    /// # Errors
    ///
    /// Returns an adapter error for malformed, oversized or venue-error payloads, or when
    /// symbol discovery is not supported by the adapter.
    fn parse_symbols(&self, _body: &[u8]) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        Err(AdapterError::new(format!(
            "{}: symbol discovery is not supported",
            self.descriptor().id()
        )))
    }

    /// Fetches the venue's complete tradable instrument list.
    ///
    /// The default implementation builds [VenueAdapter::symbols_request], waits for the
    /// adapter's request throttle, requires an HTTP 2xx response and delegates to
    /// [VenueAdapter::parse_symbols]. Paginated venues (Bybit, Coinbase) override this to
    /// follow their cursor field within [`MAX_SYMBOL_PAGES`]
    /// (crate::MAX_SYMBOL_PAGES) requests. Cancellation is honoured before and during each
    /// request.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when discovery is unsupported, cancelled, throttled out,
    /// the HTTP request fails or returns a non-2xx status, pagination loops or exceeds the
    /// page bound, or a payload is malformed.
    fn fetch_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let id = self.descriptor().id();
        if cancel.is_cancelled() {
            return Err(AdapterError::new(format!(
                "{id}: symbol discovery was cancelled"
            )));
        }
        let Some(request) = self.symbols_request() else {
            return Err(AdapterError::new(format!(
                "{id}: symbol discovery is not supported"
            )));
        };
        let response = send_symbols_request(self, client, &request, cancel, "symbol discovery")?;
        self.parse_symbols(&response.body)
    }

    /// Builds the venue server-clock HTTP request, when the venue exposes one.
    ///
    /// The default is None. Implemented for all seven wave-1 venues; Hyperliquid uses
    /// POST /info {"type":"time"} and falls back to the HTTP Date header (see
    /// [VenueAdapter::parse_server_time_response]). Requests are lightweight, bounded by
    /// [`SERVER_TIME_TIMEOUT_MS`](crate::SERVER_TIME_TIMEOUT_MS) and a 64 KiB response cap.
    fn server_time_request(&self) -> Option<HttpRequest> {
        None
    }

    /// Parses a venue server-clock HTTP response into UTC epoch milliseconds.
    ///
    /// # Errors
    ///
    /// Returns an adapter error for non-2xx responses, malformed payloads, missing or
    /// non-positive timestamps, or when server time is not supported by the adapter.
    fn parse_server_time_response(&self, response: &HttpResponse) -> Result<i64, AdapterError> {
        Err(AdapterError::new(format!(
            "{}: server time is not supported (HTTP status {})",
            self.descriptor().id(),
            response.status
        )))
    }

    /// Fetches the current venue server time as UTC epoch milliseconds.
    ///
    /// Sends [VenueAdapter::server_time_request] through the caller's [HttpClient] (honouring
    /// cancellation) and parses the response with
    /// [VenueAdapter::parse_server_time_response]. Server-clock requests do not consume the
    /// history request throttle; callers control the refresh cadence (for example once on
    /// venue selection and again on reconnect) and keep the call off the UI thread.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when server time is unsupported, cancelled, the request
    /// fails or the response cannot be parsed.
    fn fetch_server_time(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<i64, AdapterError> {
        let id = self.descriptor().id();
        if cancel.is_cancelled() {
            return Err(AdapterError::new(format!(
                "{id}: server time request was cancelled"
            )));
        }
        let Some(request) = self.server_time_request() else {
            return Err(AdapterError::new(format!(
                "{id}: server time is not supported"
            )));
        };
        let response = client.send(&request, cancel).map_err(|error| {
            AdapterError::new(format!("{id}: server time request failed: {error}"))
        })?;
        self.parse_server_time_response(&response)
    }

    /// Builds the live WebSocket trade subscription used for tick timeframes.
    ///
    /// Tick bars are built by the application from the raw trades emitted by
    /// [VenueAdapter::parse_ws_trades]; venues without a trade feed keep the default
    /// implementation and return an error.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when the series is not a supported tick series or the venue
    /// has no trade stream.
    fn trade_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        plan_trade_series(self, series).map(|_| ())?;
        Err(AdapterError::new(format!(
            "{}: trade stream is not supported",
            self.descriptor().id()
        )))
    }

    /// Parses one WebSocket text message from a trade subscription and returns the raw trades
    /// it carries, in payload order.
    ///
    /// Unrelated channels, acknowledgements, heartbeats and trades for other symbols return
    /// an empty vector. Malformed messages or venue error frames produce an adapter error.
    ///
    /// # Errors
    ///
    /// Returns an adapter error for malformed or invalid payloads and venue error frames, or
    /// when the venue has no trade stream.
    fn parse_ws_trades(
        &self,
        _series: &SeriesKey,
        _message: &str,
    ) -> Result<Vec<Trade>, AdapterError> {
        Err(AdapterError::new(format!(
            "{}: trade stream is not supported",
            self.descriptor().id()
        )))
    }

    /// Builds one bounded REST request for trade history used to seed or page tick bars.
    ///
    /// end_time requests trades at or before that UTC epoch millisecond cursor and is only
    /// accepted by venues whose descriptor declares
    /// [crate::TradeHistorySupport::TimeRange].
    ///
    /// # Errors
    ///
    /// Returns an adapter error for unsupported or non-tick series, zero or over-limit
    /// counts, an end-time cursor on a non-pageable feed, or an invalid endpoint.
    fn trade_history_request(
        &self,
        series: &SeriesKey,
        limit: usize,
        end_time: Option<Time>,
    ) -> Result<HttpRequest, AdapterError> {
        let _ = (series, limit, end_time);
        let id = self.descriptor().id();
        match self.descriptor().trade_history() {
            crate::TradeHistorySupport::None => Err(AdapterError::new(format!(
                "{id}: trade history is not supported because this venue has no public trade feed"
            ))),
            crate::TradeHistorySupport::StreamOnly => Err(AdapterError::new(format!(
                "{id}: this venue streams live trades only and has no public REST trade history"
            ))),
            _ => Err(AdapterError::new(format!(
                "{id}: trade history is not supported"
            ))),
        }
    }

    /// Parses one trade-history response body into validated raw trades.
    ///
    /// Trades may be returned in payload order; callers sort and deduplicate them. The
    /// returned trades are validated against the core trade invariants.
    ///
    /// # Errors
    ///
    /// Returns an adapter error for malformed, oversized or venue-error payloads, or when
    /// trade history is unavailable.
    fn parse_trade_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<Trade>, AdapterError> {
        let _ = (series, body);
        Err(AdapterError::new(format!(
            "{}: trade history is not supported",
            self.descriptor().id()
        )))
    }

    /// Blocks until the adapter's history rate-limit budget allows one request.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when the wait is cancelled.
    fn throttle_history_request(&self, cancel: &CancelToken) -> Result<(), AdapterError>;

    /// Fetches one page of raw trades for a tick series, newest-first venues resolved to
    /// ascending time order with duplicates removed.
    ///
    /// The default implementation validates the tick series, enforces the descriptor's
    /// per-request cap and paging capability, waits for the history throttle, requires an
    /// HTTP 2xx response capped to max_trades trades at or before end_time, and delegates
    /// parsing to [VenueAdapter::parse_trade_history]. Cancellation is honoured before the
    /// throttle and before sending.
    ///
    /// # Errors
    ///
    /// Returns an adapter error for invalid series, limits above the venue cap, paging on a
    /// venue without a time-range trade feed, network or HTTP failures, cancellation and
    /// malformed payloads.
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

    /// Fetches up to limit closed bars ending at end_time (or now), plus a forming update
    /// for the bucket containing the cutoff when the venue provides it.
    ///
    /// Respects the adapter's history rate limiter and bounded pagination.
    ///
    /// # Errors
    ///
    /// Returns an adapter error for invalid series, limits above the venue cap, network or
    /// HTTP failures, cancellation and malformed payloads.
    fn fetch_history(
        &self,
        client: &HttpClient,
        series: &SeriesKey,
        limit: usize,
        end_time: Option<Time>,
        cancel: &CancelToken,
    ) -> Result<Vec<BarUpdate>, AdapterError>;
}

/// Result of constructing one adapter for a registry.
pub type AdapterBuildResult = Result<Arc<dyn VenueAdapter>, AdapterError>;

/// One adapter that failed to construct while building a registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterRegistrationFailure {
    venue: String,
    message: String,
}

impl AdapterRegistrationFailure {
    /// Identifier passed to the registry for the failed adapter.
    pub fn venue(&self) -> &str {
        &self.venue
    }

    /// Error reported by the adapter constructor.
    pub fn message(&self) -> &str {
        &self.message
    }
}

/// Collection of constructed venue adapters plus any registration failures.
///
/// Building is isolated per venue: a failing constructor is recorded in failures and never
/// prevents the other adapters from being registered.
#[derive(Default)]
pub struct AdapterRegistry {
    adapters: Vec<Arc<dyn VenueAdapter>>,
    failures: Vec<AdapterRegistrationFailure>,
}

impl AdapterRegistry {
    /// Builds a registry from per-venue constructor results.
    pub fn from_results<I>(results: I) -> Self
    where
        I: IntoIterator<Item = (&'static str, AdapterBuildResult)>,
    {
        let mut adapters = Vec::new();
        let mut failures = Vec::new();
        for (venue, result) in results {
            match result {
                Ok(adapter) => adapters.push(adapter),
                Err(error) => failures.push(AdapterRegistrationFailure {
                    venue: venue.to_owned(),
                    message: error.message().to_owned(),
                }),
            }
        }
        Self { adapters, failures }
    }

    /// Builds the wave-1 registry with the seven keyless crypto venues.
    ///
    /// Venue order: Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit.
    pub fn wave1() -> Self {
        let results: Vec<(&'static str, AdapterBuildResult)> = vec![
            (
                "binance",
                BinanceAdapter::new().map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            ),
            (
                "bybit",
                BybitAdapter::new().map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            ),
            (
                "okx",
                OkxAdapter::new().map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            ),
            (
                "coinbase",
                CoinbaseAdapter::new().map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            ),
            (
                "kraken",
                KrakenAdapter::new().map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            ),
            (
                "hyperliquid",
                HyperliquidAdapter::new().map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            ),
            (
                "deribit",
                DeribitAdapter::new().map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            ),
        ];
        Self::from_results(results)
    }

    /// Constructed adapters in registry order.
    pub fn adapters(&self) -> &[Arc<dyn VenueAdapter>] {
        &self.adapters
    }

    /// Number of constructed adapters.
    pub fn len(&self) -> usize {
        self.adapters.len()
    }

    /// Returns true when no adapter could be constructed.
    pub fn is_empty(&self) -> bool {
        self.adapters.is_empty()
    }

    /// Registrations that failed while building the registry.
    pub fn failures(&self) -> &[AdapterRegistrationFailure] {
        &self.failures
    }

    /// Consumes the registry and returns the constructed adapters.
    pub fn into_adapters(self) -> Vec<Arc<dyn VenueAdapter>> {
        self.adapters
    }

    /// Looks up an adapter by uppercase venue code ("BINANCE") or lowercase adapter id ("binance").
    pub fn by_venue(&self, venue_or_id: &str) -> Option<Arc<dyn VenueAdapter>> {
        let needle = venue_or_id.trim();
        self.adapters
            .iter()
            .find(|adapter| {
                let descriptor = adapter.descriptor();
                descriptor.venue_code().eq_ignore_ascii_case(needle)
                    || descriptor.id().eq_ignore_ascii_case(needle)
            })
            .cloned()
    }
}

impl std::fmt::Debug for AdapterRegistry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AdapterRegistry")
            .field(
                "adapters",
                &self
                    .adapters
                    .iter()
                    .map(|adapter| adapter.descriptor().id())
                    .collect::<Vec<_>>(),
            )
            .field("failures", &self.failures)
            .finish()
    }
}

/// Returns the seven wave-1 keyless crypto adapters that constructed successfully.
pub fn wave1_adapters() -> Vec<Arc<dyn VenueAdapter>> {
    AdapterRegistry::wave1().into_adapters()
}

/// Looks up one wave-1 adapter by venue code or adapter id.
pub fn adapter_for_venue(venue_or_id: &str) -> Option<Arc<dyn VenueAdapter>> {
    AdapterRegistry::wave1().by_venue(venue_or_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::descriptor::{RateLimitBasis, TradeHistorySupport};
    use crate::placeholder::PlaceholderAdapter;
    use ochart_core::{ContractStyle, VolumeUnit};

    #[test]
    fn wave1_registry_constructs_all_seven_venues() {
        let registry = AdapterRegistry::wave1();
        assert!(registry.failures().is_empty(), "{:?}", registry.failures());
        assert_eq!(registry.len(), 7);
        assert!(!registry.is_empty());
        let ids: Vec<&str> = registry
            .adapters()
            .iter()
            .map(|adapter| adapter.descriptor().id())
            .collect();
        assert_eq!(
            ids,
            vec![
                "binance",
                "bybit",
                "okx",
                "coinbase",
                "kraken",
                "hyperliquid",
                "deribit"
            ]
        );
        let venues: Vec<&str> = registry
            .adapters()
            .iter()
            .map(|adapter| adapter.descriptor().venue_code())
            .collect();
        assert_eq!(
            venues,
            vec![
                "BINANCE",
                "BYBIT",
                "OKX",
                "COINBASE",
                "KRAKEN",
                "HYPERLIQUID",
                "DERIBIT"
            ]
        );
        for adapter in registry.adapters() {
            assert!(
                registry
                    .by_venue(adapter.descriptor().venue_code())
                    .is_some()
            );
            assert!(registry.by_venue(adapter.descriptor().id()).is_some());
        }
        assert!(registry.by_venue("unknown").is_none());
        assert_eq!(wave1_adapters().len(), 7);
        assert_eq!(
            adapter_for_venue("OKX").expect("okx").descriptor().id(),
            "okx"
        );
    }

    #[test]
    fn failing_adapter_does_not_break_others() {
        let mut results: Vec<(&'static str, AdapterBuildResult)> = AdapterRegistry::wave1()
            .into_adapters()
            .into_iter()
            .map(|adapter| {
                let id = match adapter.descriptor().id() {
                    "binance" => "binance",
                    "bybit" => "bybit",
                    "okx" => "okx",
                    "coinbase" => "coinbase",
                    "kraken" => "kraken",
                    "hyperliquid" => "hyperliquid",
                    _ => "deribit",
                };
                (id, Ok(adapter))
            })
            .collect();
        results.insert(
            2,
            (
                "broken",
                Err(AdapterError::new("simulated constructor failure")),
            ),
        );
        let registry = AdapterRegistry::from_results(results);
        assert_eq!(registry.len(), 7);
        assert_eq!(registry.failures().len(), 1);
        let failure = &registry.failures()[0];
        assert_eq!(failure.venue(), "broken");
        assert_eq!(failure.message(), "simulated constructor failure");
        assert!(registry.by_venue("BINANCE").is_some());
        assert!(registry.by_venue("DERIBIT").is_some());
        assert!(registry.by_venue("broken").is_none());
    }

    #[test]
    fn descriptor_metadata_is_complete_for_all_wave1_adapters() {
        for adapter in wave1_adapters() {
            let descriptor = adapter.descriptor();
            let id = descriptor.id();
            assert!(!descriptor.display_name().is_empty(), "{id}");
            assert_eq!(descriptor.asset_class().as_str(), "crypto", "{id}");
            assert!(descriptor.supports_history(), "{id}");
            assert!(descriptor.supports_live(), "{id}");
            assert_eq!(descriptor.intervals().len(), 8, "{id}");
            for timeframe in Timeframe::ALL {
                let support = descriptor.interval(timeframe).expect("mapped");
                assert!(!support.venue_interval().is_empty(), "{id} {timeframe}");
                assert!(support.timeframe() == timeframe);
                let base = support.base_timeframe();
                assert!(
                    timeframe.duration_ms().unwrap_or(0) > 0
                        && base.duration_ms().is_some_and(|base_ms| {
                            timeframe.duration_ms().is_some_and(|ms| ms % base_ms == 0)
                        }),
                    "{id} {timeframe}"
                );
            }
            assert!(!descriptor.history_note().is_empty(), "{id}");
            assert!(!descriptor.terms_class().is_empty(), "{id}");
            assert!(!descriptor.attribution_text().is_empty(), "{id}");
            assert!(
                descriptor
                    .attribution_text()
                    .contains(descriptor.display_name()),
                "{id}"
            );
            assert_eq!(descriptor.terms_snapshot_date(), "2026-12-25", "{id}");
            assert!(descriptor.docs_url().starts_with("https://"), "{id}");
            assert!(descriptor.local_use_notice().contains("local"), "{id}");
            assert!(
                descriptor.local_use_notice().contains("redistribution"),
                "{id}"
            );
            assert!(!descriptor.payload_notes().is_empty(), "{id}");
            assert!(!descriptor.rate_limits().is_empty(), "{id}");
            for spec in descriptor.rate_limits() {
                assert!(spec.build_limiter().is_ok(), "{id}");
                assert!(spec.client_rate_per_second() > 0.0, "{id}");
                assert!(spec.client_burst() >= 1.0, "{id}");
                assert!(!spec.note().is_empty(), "{id}");
                match spec.basis() {
                    RateLimitBasis::Published => {
                        assert!(spec.is_published(), "{id}");
                        assert!(spec.within_documented_limits(), "{id} {}", spec.name());
                        assert!(
                            spec.documented_requests().is_some_and(|value| value > 0),
                            "{id}"
                        );
                        assert!(
                            spec.documented_window_ms().is_some_and(|value| value > 0),
                            "{id}"
                        );
                        assert!(
                            spec.documented_burst().is_some_and(|value| value >= 1.0),
                            "{id}"
                        );
                        assert!(spec.documented_rate_per_second().is_some(), "{id}");
                    }
                    RateLimitBasis::UnpublishedFallback => {
                        assert!(!spec.is_published(), "{id}");
                        assert!(!spec.within_documented_limits(), "{id}");
                        assert!(spec.documented_requests().is_none(), "{id}");
                        assert!(spec.documented_window_ms().is_none(), "{id}");
                        assert!(spec.documented_burst().is_none(), "{id}");
                        assert!(spec.documented_rate_per_second().is_none(), "{id}");
                    }
                }
            }
            assert!(descriptor.primary_rate_limit().is_ok());
        }
    }

    #[test]
    fn rate_budgets_match_the_snapshot_and_mark_unpublished_fallbacks() {
        let expectations: &[(&str, u32, u64, f64)] = &[
            ("binance", 6_000, 60_000, 6_000.0),
            ("bybit", 600, 5_000, 600.0),
            ("okx", 20, 2_000, 20.0),
            ("kraken", 1, 3_000, 15.0),
            ("hyperliquid", 1_200, 60_000, 1_200.0),
        ];
        for (id, requests, window_ms, burst) in expectations {
            let adapter = adapter_for_venue(id).expect("adapter");
            let spec = adapter
                .descriptor()
                .primary_rate_limit()
                .expect("primary rate limit");
            assert_eq!(spec.basis(), RateLimitBasis::Published, "{id}");
            assert!(spec.is_published(), "{id}");
            assert_eq!(spec.documented_requests(), Some(*requests), "{id}");
            assert_eq!(spec.documented_window_ms(), Some(*window_ms), "{id}");
            assert_eq!(spec.documented_burst(), Some(*burst), "{id}");
            let documented_rate = f64::from(*requests) * 1_000.0 / *window_ms as f64;
            assert!(
                (spec.documented_rate_per_second().expect("documented rate") - documented_rate)
                    .abs()
                    < 1e-9,
                "{id}"
            );
            assert!(spec.within_documented_limits(), "{id}");
            assert!(
                spec.client_rate_per_second() <= documented_rate + 1e-9,
                "{id}"
            );
            assert!(spec.client_burst() <= *burst, "{id}");
            assert!(spec.build_limiter().is_ok(), "{id}");
        }

        // Coinbase REST and Deribit credit limits were not published in the snapshot:
        // their specs are explicit fallbacks with no synthesized documented figures.
        for (id, rate, burst, note_needle) in [
            ("coinbase", 1.5, 3.0, "REST public limits were not read"),
            ("deribit", 1.0, 3.0, "were not published"),
        ] {
            let adapter = adapter_for_venue(id).expect("adapter");
            let spec = adapter
                .descriptor()
                .primary_rate_limit()
                .expect("primary rate limit");
            assert_eq!(spec.basis(), RateLimitBasis::UnpublishedFallback, "{id}");
            assert!(!spec.is_published(), "{id}");
            assert!(!spec.within_documented_limits(), "{id}");
            assert_eq!(spec.documented_requests(), None, "{id}");
            assert_eq!(spec.documented_window_ms(), None, "{id}");
            assert_eq!(spec.documented_burst(), None, "{id}");
            assert_eq!(spec.documented_rate_per_second(), None, "{id}");
            assert_eq!(spec.client_rate_per_second(), rate, "{id}");
            assert_eq!(spec.client_burst(), burst, "{id}");
            assert!(spec.note().contains(note_needle), "{id}: {}", spec.note());
            assert!(spec.build_limiter().is_ok(), "{id}");
        }

        let kraken = adapter_for_venue("kraken").expect("kraken");
        let spec = kraken.descriptor().primary_rate_limit().expect("kraken");
        assert!(spec.client_rate_per_second() <= 0.33 + 1e-9);
        assert!(spec.note().contains("0.33"));
        let okx = adapter_for_venue("okx").expect("okx");
        assert!(
            okx.descriptor()
                .primary_rate_limit()
                .expect("okx")
                .name()
                .contains("history-candles")
        );
    }

    #[test]
    fn interval_mappings_mark_native_and_derived_timeframes() {
        let expect_mode =
            |id: &str, timeframe: Timeframe, native: bool, base: Timeframe, code: &str| {
                let adapter = adapter_for_venue(id).expect("adapter");
                let support = adapter
                    .descriptor()
                    .interval(timeframe)
                    .unwrap_or_else(|| panic!("{id} {}", timeframe.code()));
                assert_eq!(support.is_native(), native, "{id} {}", timeframe.code());
                assert_eq!(support.venue_interval(), code, "{id} {}", timeframe.code());
                assert_eq!(support.base_timeframe(), base, "{id} {}", timeframe.code());
            };
        expect_mode("binance", Timeframe::W1, false, Timeframe::D1, "1d");
        expect_mode("binance", Timeframe::D1, true, Timeframe::D1, "1d");
        expect_mode("bybit", Timeframe::W1, false, Timeframe::D1, "D");
        expect_mode("bybit", Timeframe::H4, true, Timeframe::H4, "240");
        expect_mode("okx", Timeframe::D1, true, Timeframe::D1, "1Dutc");
        expect_mode("okx", Timeframe::W1, false, Timeframe::D1, "1Dutc");
        expect_mode("okx", Timeframe::H4, true, Timeframe::H4, "4H");
        expect_mode("coinbase", Timeframe::H4, true, Timeframe::H4, "FOUR_HOUR");
        expect_mode("coinbase", Timeframe::W1, false, Timeframe::D1, "ONE_DAY");
        expect_mode("coinbase", Timeframe::D1, true, Timeframe::D1, "ONE_DAY");
        expect_mode("kraken", Timeframe::W1, true, Timeframe::W1, "10080");
        expect_mode("kraken", Timeframe::H4, true, Timeframe::H4, "240");
        expect_mode("hyperliquid", Timeframe::W1, true, Timeframe::W1, "1w");
        expect_mode("hyperliquid", Timeframe::H4, true, Timeframe::H4, "4h");
        expect_mode("deribit", Timeframe::H4, false, Timeframe::H1, "60");
        expect_mode("deribit", Timeframe::D1, false, Timeframe::H1, "60");
        expect_mode("deribit", Timeframe::W1, false, Timeframe::H1, "60");
        expect_mode("deribit", Timeframe::H1, true, Timeframe::H1, "60");

        let kraken = adapter_for_venue("kraken").expect("kraken");
        assert!(kraken.descriptor().history_note().contains("720"));
        let hyper = adapter_for_venue("hyperliquid").expect("hyperliquid");
        assert!(hyper.descriptor().history_note().contains("5,000"));
        let deribit = adapter_for_venue("deribit").expect("deribit");
        assert!(deribit.descriptor().history_note().contains("08:00 UTC"));
        let okx = adapter_for_venue("okx").expect("okx");
        assert!(okx.descriptor().payload_notes().contains("UTC+8"));
        let coinbase = adapter_for_venue("coinbase").expect("coinbase");
        assert!(
            coinbase
                .descriptor()
                .payload_notes()
                .contains("market_trades")
        );
    }

    #[test]
    fn symbol_lists_mapping_and_search_work_for_all_adapters() {
        for adapter in wave1_adapters() {
            let descriptor = adapter.descriptor();
            let defaults = adapter.default_symbols();
            assert!(defaults.len() >= 4, "{}", descriptor.id());
            for symbol in &defaults {
                assert_eq!(symbol.venue(), descriptor.venue_code());
                assert!(!symbol.venue_symbol().is_empty());
                assert!(!symbol.display_name().is_empty());
                let key = symbol
                    .series_key(Timeframe::M1)
                    .expect("default symbol is a valid series key");
                adapter
                    .validate_series(&key)
                    .unwrap_or_else(|error| panic!("{}: {error}", descriptor.id()));
                let resolved = adapter
                    .canonical_symbol(symbol.symbol())
                    .unwrap_or_else(|| panic!("{}: default not resolvable", descriptor.id()));
                assert_eq!(&resolved, symbol);
                let lower = adapter
                    .canonical_symbol(&symbol.symbol().to_ascii_lowercase())
                    .expect("case-insensitive lookup");
                assert_eq!(&lower, symbol);
            }
            let first = &defaults[0];
            let results = adapter.search_symbols(first.base(), 3);
            assert!(!results.is_empty(), "{}", descriptor.id());
            assert!(results.len() <= 3);
            assert!(
                results
                    .iter()
                    .any(|symbol| symbol.symbol() == first.symbol()),
                "{}",
                descriptor.id()
            );
            assert!(adapter.search_symbols("", 100).len() >= defaults.len());
            assert!(adapter.search_symbols("", 0).is_empty());
            assert!(adapter.canonical_symbol("").is_none());
            assert!(adapter.canonical_symbol("   ").is_none());
            assert!(adapter.canonical_symbol("bad symbol with spaces").is_none());
        }
    }

    #[test]
    fn generic_symbols_map_where_the_venue_format_allows() {
        let cases = [
            ("binance", "PEPEUSDT", "PEPEUSDT"),
            ("bybit", "PEPEUSDT", "PEPEUSDT"),
            ("okx", "PEPE-USDT", "PEPE-USDT"),
            ("coinbase", "PEPE-USD", "PEPE-USD"),
            ("kraken", "PEPEUSD", "PEPEUSD"),
            ("hyperliquid", "PEPE", "PEPE"),
            ("deribit", "ETH-PERPETUAL", "ETH-PERPETUAL"),
        ];
        for (id, input, expected) in cases {
            let adapter = adapter_for_venue(id).expect("adapter");
            let symbol = adapter
                .canonical_symbol(input)
                .unwrap_or_else(|| panic!("{id}: {input} should map"));
            assert_eq!(symbol.symbol(), expected, "{id}");
            assert_eq!(symbol.venue_symbol(), expected, "{id}");
            let key = symbol.series_key(Timeframe::M5).expect("series");
            adapter.validate_series(&key).expect("valid series");
        }
        let binance = adapter_for_venue("binance").expect("binance");
        let pep = binance.canonical_symbol("PEPEUSDT").expect("pepe");
        assert_eq!(pep.base(), "PEPE");
        assert_eq!(pep.quote(), "USDT");
        assert_eq!(pep.display_name(), "PEPE/USDT");
        assert!(binance.canonical_symbol("PEPE/USDT").is_some());
        assert_eq!(
            binance
                .canonical_symbol("BTC-USD")
                .expect("compacted pair")
                .symbol(),
            "BTCUSD"
        );
        let okx = adapter_for_venue("okx").expect("okx");
        assert!(okx.canonical_symbol("PEPEUSDT").is_none());
        let coinbase = adapter_for_venue("coinbase").expect("coinbase");
        assert!(coinbase.canonical_symbol("PEPEUSD").is_none());
        let kraken = adapter_for_venue("kraken").expect("kraken");
        assert_eq!(
            kraken
                .canonical_symbol("PEPE/USD")
                .expect("generic kraken pair")
                .symbol(),
            "PEPEUSD"
        );
        assert!(
            adapter_for_venue("deribit")
                .expect("deribit")
                .canonical_symbol("BTCUSDT")
                .is_none()
        );
    }

    #[test]
    fn validate_series_rejects_wrong_venue_symbol_case_and_non_canonical() {
        let adapter = adapter_for_venue("binance").expect("binance");
        let wrong_venue = SeriesKey::new("BYBIT", "BTCUSDT", Timeframe::M1).expect("key");
        assert!(adapter.validate_series(&wrong_venue).is_err());
        let wrong_symbol =
            SeriesKey::new("BINANCE", "NOTAREALSYMBOL-", Timeframe::M1).expect("key");
        assert!(adapter.validate_series(&wrong_symbol).is_err());
        let lower = SeriesKey::new("BINANCE", "btcusdt", Timeframe::M1).expect("key");
        let error = adapter.validate_series(&lower).expect_err("case");
        assert!(
            error.message().contains("not canonical"),
            "{}",
            error.message()
        );
        for timeframe in Timeframe::ALL {
            let key = SeriesKey::new("BINANCE", "BTCUSDT", timeframe).expect("key");
            adapter
                .validate_series(&key)
                .expect("all timeframes mapped");
        }
        let placeholder = PlaceholderAdapter::new();
        let key = SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("key");
        let mut updates = Vec::new();
        struct Sink<'a>(&'a mut Vec<BarUpdate>);
        impl ochart_sdk::BarSink for Sink<'_> {
            fn on_update(&mut self, update: BarUpdate) {
                self.0.push(update);
            }
        }
        let mut sink = Sink(&mut updates);
        // Placeholder stays an ochart-sdk DataAdapter independent of the venue registry.
        ochart_sdk::DataAdapter::fetch(
            &placeholder,
            &ochart_sdk::FetchRequest::new(key, 1),
            &mut sink,
        )
        .expect("placeholder still works");
        assert_eq!(updates.len(), 2);
    }

    #[test]
    fn history_cap_divides_base_budget_by_aggregation_ratio() {
        assert_eq!(
            history_cap_for(10_000, Timeframe::M1, Timeframe::M1),
            10_000
        );
        assert_eq!(history_cap_for(10_000, Timeframe::H1, Timeframe::H4), 2_500);
        assert_eq!(history_cap_for(20_000, Timeframe::H1, Timeframe::W1), 119);
        assert_eq!(history_cap_for(720, Timeframe::M1, Timeframe::M1), 720);
        assert_eq!(history_cap_for(10, Timeframe::H4, Timeframe::M1), 0);
        assert_eq!(history_cap_for(1, Timeframe::H1, Timeframe::D1), 1);
    }

    #[test]
    fn trade_feed_capabilities_are_honest_and_tick_series_validate() {
        let expectations: &[(&str, TradeHistorySupport)] = &[
            (
                "binance",
                TradeHistorySupport::TimeRange { max_trades: 1_000 },
            ),
            ("bybit", TradeHistorySupport::Recent { max_trades: 1_000 }),
            ("okx", TradeHistorySupport::Recent { max_trades: 500 }),
            ("coinbase", TradeHistorySupport::Recent { max_trades: 100 }),
            ("kraken", TradeHistorySupport::Recent { max_trades: 1_000 }),
            ("hyperliquid", TradeHistorySupport::StreamOnly),
            (
                "deribit",
                TradeHistorySupport::TimeRange { max_trades: 1_000 },
            ),
        ];
        for adapter in wave1_adapters() {
            let descriptor = adapter.descriptor();
            let (_, expected) = expectations
                .iter()
                .find(|(id, _)| *id == descriptor.id())
                .expect("capability expectation");
            assert_eq!(descriptor.trade_history(), *expected, "{}", descriptor.id());
            assert!(descriptor.supports_trades(), "{}", descriptor.id());
            assert!(
                !descriptor.trade_history_note().is_empty(),
                "{}",
                descriptor.id()
            );
            let symbol = adapter.default_symbols()[0].clone();
            for timeframe in [
                Timeframe::Ticks(1),
                Timeframe::Ticks(3),
                Timeframe::Ticks(10),
                Timeframe::Ticks(1_000),
            ] {
                let key = symbol.series_key(timeframe).expect("tick key");
                adapter.validate_series(&key).unwrap_or_else(|error| {
                    panic!("{} {}: {error}", descriptor.id(), timeframe.code())
                });
                assert!(
                    descriptor.interval(timeframe).is_none(),
                    "{}",
                    descriptor.id()
                );
                assert!(
                    adapter.history_request(&key, 1, None).is_err(),
                    "{} {} must not build candle requests",
                    descriptor.id(),
                    timeframe.code()
                );
                assert!(
                    adapter.live_subscription(&key).is_err(),
                    "{}",
                    descriptor.id()
                );
                let sub = adapter
                    .trade_subscription(&key)
                    .expect("trade subscription");
                assert!(!sub.ws_url.to_string().is_empty(), "{}", descriptor.id());
            }
            let bad = SeriesKey::new(
                descriptor.venue_code(),
                symbol.symbol(),
                Timeframe::Ticks(0),
            )
            .expect("key");
            assert!(
                adapter.validate_series(&bad).is_err(),
                "{}",
                descriptor.id()
            );
            let too_many = SeriesKey::new(
                descriptor.venue_code(),
                symbol.symbol(),
                Timeframe::Ticks(1_000_001),
            )
            .expect("key");
            assert!(
                adapter.validate_series(&too_many).is_err(),
                "{}",
                descriptor.id()
            );
        }
    }
    struct MultiMarketAdapter {
        inner: BinanceAdapter,
        instruments: Vec<CanonicalSymbol>,
    }

    impl MultiMarketAdapter {
        fn new() -> Self {
            let inner = BinanceAdapter::new().expect("binance");
            let expiry_a = Expiry::parse("2027-03-27").expect("expiry a");
            let expiry_b = Expiry::parse("2027-06-26").expect("expiry b");
            let expired = Expiry::parse("2020-01-01").expect("expired");
            let instruments = vec![
                CanonicalSymbol::new("BINANCE", "BTCUSDT", "BTCUSDT", "BTC/USDT", "BTC", "USDT")
                    .expect("spot"),
                CanonicalSymbol::for_instrument(
                    "BINANCE",
                    "BTCUSDT",
                    "BTCUSDT",
                    "BTC/USDT",
                    "BTC",
                    "USDT",
                    "BTC / USDT Perpetual",
                    MarketType::Perpetual,
                    None,
                    ContractStyle::Linear,
                    VolumeUnit::BaseAsset,
                    None,
                )
                .expect("perp"),
                CanonicalSymbol::for_instrument(
                    "BINANCE",
                    "BTCUSDT_270326",
                    "BTCUSDT_270326",
                    "BTC/USDT 270326",
                    "BTC",
                    "USDT",
                    "BTC / USDT 27Mar26",
                    MarketType::Future,
                    Some(expiry_a),
                    ContractStyle::Linear,
                    VolumeUnit::Contracts,
                    Some(100.0),
                )
                .expect("march"),
                CanonicalSymbol::for_instrument(
                    "BINANCE",
                    "BTCUSDT_270326",
                    "BTCUSDT_270326",
                    "BTC/USDT 270326",
                    "BTC",
                    "USDT",
                    "BTC / USDT 26Jun26",
                    MarketType::Future,
                    Some(expiry_b),
                    ContractStyle::Linear,
                    VolumeUnit::Contracts,
                    Some(100.0),
                )
                .expect("june"),
                CanonicalSymbol::for_instrument(
                    "BINANCE",
                    "BTCUSDT_200101",
                    "BTCUSDT_200101",
                    "BTC/USDT 200101",
                    "BTC",
                    "USDT",
                    "BTC / USDT 01Jan20",
                    MarketType::Future,
                    Some(expired),
                    ContractStyle::Linear,
                    VolumeUnit::Contracts,
                    Some(100.0),
                )
                .expect("expired"),
            ];
            Self { inner, instruments }
        }
    }

    impl VenueAdapter for MultiMarketAdapter {
        fn descriptor(&self) -> &VenueDescriptor {
            self.inner.descriptor()
        }

        fn default_symbols(&self) -> Vec<CanonicalSymbol> {
            self.instruments.clone()
        }

        fn canonical_symbol(&self, input: &str) -> Option<CanonicalSymbol> {
            self.instruments
                .iter()
                .find(|symbol| symbol.symbol() == input)
                .cloned()
        }

        fn canonical_instrument(
            &self,
            input: &str,
            market_type: MarketType,
            expiry: Option<Expiry>,
        ) -> Option<CanonicalSymbol> {
            self.instruments
                .iter()
                .find(|symbol| {
                    symbol.symbol() == input
                        && symbol.market_type() == market_type
                        && symbol.expiry() == expiry
                })
                .cloned()
        }

        fn max_history_bars(&self, timeframe: Timeframe) -> usize {
            self.inner.max_history_bars(timeframe)
        }

        fn history_request(
            &self,
            series: &SeriesKey,
            limit: usize,
            end_time: Option<Time>,
        ) -> Result<HttpRequest, AdapterError> {
            self.inner.history_request(series, limit, end_time)
        }

        fn parse_history(
            &self,
            series: &SeriesKey,
            body: &[u8],
        ) -> Result<Vec<BarUpdate>, AdapterError> {
            self.inner.parse_history(series, body)
        }

        fn live_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
            plan_series(self, series)?;
            self.inner.live_subscription(series)
        }

        fn handle_ws_message(
            &self,
            series: &SeriesKey,
            message: &str,
        ) -> Result<Vec<BarUpdate>, AdapterError> {
            self.inner.handle_ws_message(series, message)
        }

        fn throttle_history_request(&self, cancel: &CancelToken) -> Result<(), AdapterError> {
            self.inner.throttle_history_request(cancel)
        }

        fn fetch_history(
            &self,
            client: &HttpClient,
            series: &SeriesKey,
            limit: usize,
            end_time: Option<Time>,
            cancel: &CancelToken,
        ) -> Result<Vec<BarUpdate>, AdapterError> {
            self.inner
                .fetch_history(client, series, limit, end_time, cancel)
        }
    }

    #[test]
    fn spot_and_perpetual_with_same_ticker_resolve_to_distinct_canonicals() {
        let adapter = MultiMarketAdapter::new();
        let spot_key = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).expect("spot key");
        let perp_key = SeriesKey::for_market(
            "BINANCE",
            MarketType::Perpetual,
            "BTCUSDT",
            None,
            Timeframe::M1,
        )
        .expect("perp key");
        let spot_plan = plan_series(&adapter, &spot_key).expect("spot plan");
        let perp_plan = plan_series(&adapter, &perp_key).expect("perp plan");
        assert_eq!(spot_plan.canonical.market_type(), MarketType::Spot);
        assert_eq!(perp_plan.canonical.market_type(), MarketType::Perpetual);
        assert_eq!(perp_plan.canonical.contract_style(), ContractStyle::Linear);
        assert_ne!(spot_plan.canonical, perp_plan.canonical);
        assert_eq!(spot_key.to_string(), "BINANCE:BTCUSDT");
        assert_eq!(perp_key.to_string(), "BINANCE:BTCUSDT:perp");
        assert!(adapter.validate_live_series(&perp_key).is_ok());
    }

    #[test]
    fn dated_futures_separate_by_expiry_and_reject_expired_live_subscriptions() {
        let adapter = MultiMarketAdapter::new();
        let march = Expiry::parse("2027-03-27").expect("march");
        let june = Expiry::parse("2027-06-26").expect("june");
        let past = Expiry::parse("2020-01-01").expect("past");
        let march_key = SeriesKey::for_market(
            "BINANCE",
            MarketType::Future,
            "BTCUSDT_270326",
            Some(march),
            Timeframe::M1,
        )
        .expect("march key");
        let june_key = SeriesKey::for_market(
            "BINANCE",
            MarketType::Future,
            "BTCUSDT_270326",
            Some(june),
            Timeframe::M1,
        )
        .expect("june key");
        let wrong_expiry = SeriesKey::for_market(
            "BINANCE",
            MarketType::Future,
            "BTCUSDT_270326",
            Some(Expiry::parse("2028-03-27").expect("unknown")),
            Timeframe::M1,
        )
        .expect("wrong expiry key");
        assert_eq!(
            plan_series(&adapter, &march_key)
                .expect("march plan")
                .canonical
                .description(),
            "BTC / USDT 27Mar26"
        );
        assert_eq!(
            plan_series(&adapter, &june_key)
                .expect("june plan")
                .canonical
                .description(),
            "BTC / USDT 26Jun26"
        );
        assert!(plan_series(&adapter, &wrong_expiry).is_err());
        assert!(adapter.validate_series(&march_key).is_ok());

        let expired_key = SeriesKey::for_market(
            "BINANCE",
            MarketType::Future,
            "BTCUSDT_200101",
            Some(past),
            Timeframe::M1,
        )
        .expect("expired key");
        let error = adapter
            .live_subscription(&expired_key)
            .expect_err("expired contract has no live subscription");
        assert!(error.message().contains("expired"), "{error}");
        let explicit_error = adapter
            .validate_live_series(&expired_key)
            .expect_err("expired live validation");
        assert!(
            explicit_error.message().contains("expired"),
            "{explicit_error}"
        );
    }

    /// Spot-only stub used to test the default `canonical_instrument` behaviour without
    /// tying it to any real venue's market coverage.
    struct SpotOnlyStub {
        inner: BinanceAdapter,
        spot: CanonicalSymbol,
    }

    impl SpotOnlyStub {
        fn new() -> Self {
            Self {
                inner: BinanceAdapter::new().expect("binance"),
                spot: CanonicalSymbol::new(
                    "BINANCE", "BTCUSDT", "BTCUSDT", "BTC/USDT", "BTC", "USDT",
                )
                .expect("spot"),
            }
        }
    }

    impl VenueAdapter for SpotOnlyStub {
        fn descriptor(&self) -> &VenueDescriptor {
            self.inner.descriptor()
        }

        fn default_symbols(&self) -> Vec<CanonicalSymbol> {
            vec![self.spot.clone()]
        }

        fn canonical_symbol(&self, input: &str) -> Option<CanonicalSymbol> {
            (input == self.spot.symbol()).then(|| self.spot.clone())
        }

        fn max_history_bars(&self, timeframe: Timeframe) -> usize {
            self.inner.max_history_bars(timeframe)
        }

        fn history_request(
            &self,
            series: &SeriesKey,
            limit: usize,
            end_time: Option<Time>,
        ) -> Result<HttpRequest, AdapterError> {
            self.inner.history_request(series, limit, end_time)
        }

        fn parse_history(
            &self,
            series: &SeriesKey,
            body: &[u8],
        ) -> Result<Vec<BarUpdate>, AdapterError> {
            self.inner.parse_history(series, body)
        }

        fn live_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
            self.inner.live_subscription(series)
        }

        fn handle_ws_message(
            &self,
            series: &SeriesKey,
            message: &str,
        ) -> Result<Vec<BarUpdate>, AdapterError> {
            self.inner.handle_ws_message(series, message)
        }

        fn throttle_history_request(&self, cancel: &CancelToken) -> Result<(), AdapterError> {
            self.inner.throttle_history_request(cancel)
        }

        fn fetch_history(
            &self,
            client: &HttpClient,
            series: &SeriesKey,
            limit: usize,
            end_time: Option<Time>,
            cancel: &CancelToken,
        ) -> Result<Vec<BarUpdate>, AdapterError> {
            self.inner
                .fetch_history(client, series, limit, end_time, cancel)
        }
    }

    #[test]
    fn default_canonical_instrument_keeps_legacy_spot_compatibility() {
        let spot_only = SpotOnlyStub::new();
        assert_eq!(
            spot_only
                .canonical_instrument("BTCUSDT", MarketType::Spot, None)
                .expect("spot")
                .market_type(),
            MarketType::Spot
        );
        assert!(
            spot_only
                .canonical_instrument("BTCUSDT", MarketType::Perpetual, None)
                .is_none()
        );
        assert!(
            spot_only
                .canonical_instrument(
                    "BTCUSDT",
                    MarketType::Spot,
                    Expiry::parse("2026-03-27").ok()
                )
                .is_none()
        );
        let legacy_perp = adapter_for_venue("hyperliquid").expect("hyperliquid");
        let mapped = legacy_perp
            .canonical_instrument("BTC", MarketType::Spot, None)
            .expect("legacy spot key resolves Hyperliquid perpetual");
        assert_eq!(mapped.market_type(), MarketType::Perpetual);
        assert_eq!(mapped.contract_style(), ContractStyle::Spot);
        let explicit_perp = SeriesKey::for_market(
            "HYPERLIQUID",
            MarketType::Perpetual,
            "BTC",
            None,
            Timeframe::M1,
        )
        .expect("explicit perp");
        assert!(legacy_perp.validate_series(&explicit_perp).is_ok());
        let explicit_spot =
            SeriesKey::for_market("HYPERLIQUID", MarketType::Spot, "BTC", None, Timeframe::M1)
                .expect("explicit spot");
        assert!(legacy_perp.validate_series(&explicit_spot).is_err());
    }
}
