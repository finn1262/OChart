//! Venue capability and terms metadata carried by every adapter.

use std::fmt;

use ochart_core::{SessionCalendar, Timeframe};
use ochart_net::RateLimiter;
use ochart_sdk::AdapterError;

/// Snapshot date of the venue terms, limits and endpoints recorded in the metadata.
///
/// The catalogue in docs/data-sources.md was read on this date and must be re-checked
/// before an adapter changes or a release ships.
pub const TERMS_SNAPSHOT_DATE: &str = "2026-12-25";

/// Plain-language notice shown with every keyless venue adapter.
pub const KEYLESS_LOCAL_USE_NOTICE: &str = "Keyless public market data for a private local OChart instance only. \
Not for redistribution, public display or commercial use without the venue's written permission. \
OChart is not affiliated with or endorsed by this venue; provider names identify the data source only.";

/// Asset class served by a venue adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AssetClass {
    /// Spot, perpetual and options crypto market data.
    Crypto,
}

impl AssetClass {
    /// Lowercase display code, for example "crypto".
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Crypto => "crypto",
        }
    }
}

impl fmt::Display for AssetClass {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Venue execution/exchange type used by the symbol search exchange-type filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExchangeType {
    /// Centralised exchange (order book operated by a company).
    Centralized,
    /// Decentralised on-chain venue.
    Decentralized,
}

impl ExchangeType {
    /// Short label shown in the symbol search filter and badge ("CEX", "DEX").
    pub const fn label(self) -> &'static str {
        match self {
            Self::Centralized => "CEX",
            Self::Decentralized => "DEX",
        }
    }

    /// Stable lowercase identifier.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Centralized => "cex",
            Self::Decentralized => "dex",
        }
    }
}

impl fmt::Display for ExchangeType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}
/// How a P3 extended timeframe is produced for one venue, honestly declaring its source.
///
/// This is a capability descriptor, not a promise of history depth: trade-derived intervals
/// are bounded by the venue's [`TradeHistorySupport`] and native/derived candle intervals are
/// bounded by the venue's history endpoint and [`VenueDescriptor::history_note`]. No interval
/// is ever fabricated from synthetic or interpolated bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtendedIntervalSource {
    /// Aggregated deterministically from a mapped candle timeframe `base`.
    Candle {
        /// Finest mapped candle timeframe used as the aggregation source.
        base: Timeframe,
    },
    /// Built from raw trades (ticks, ranges, or seconds when the venue publishes no second
    /// candles); history coverage is limited by [`TradeHistorySupport`].
    Trades,
    /// Unavailable: neither a suitable candle base nor a raw trade feed exists.
    Unsupported,
}

impl ExtendedIntervalSource {
    /// Returns true when the venue can produce this interval from a real source.
    pub const fn is_supported(self) -> bool {
        !matches!(self, Self::Unsupported)
    }

    /// Returns true when the interval requires a raw trade feed.
    pub const fn requires_trades(self) -> bool {
        matches!(self, Self::Trades)
    }
}

/// How an OChart timeframe is produced from a venue's history feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntervalMode {
    /// The venue serves candles whose UTC bucket matches the OChart timeframe.
    Native,
    /// The adapter requests candles of the base timeframe and aggregates them to the OChart timeframe.
    Derived {
        /// Smaller OChart timeframe fetched from the venue before aggregation.
        base: Timeframe,
    },
}

impl IntervalMode {
    /// Returns true when the venue serves this timeframe directly.
    pub const fn is_native(self) -> bool {
        matches!(self, Self::Native)
    }

    /// Returns the OChart timeframe requested from the venue (the timeframe itself when native).
    pub const fn base_timeframe(self, timeframe: Timeframe) -> Timeframe {
        match self {
            Self::Native => timeframe,
            Self::Derived { base } => base,
        }
    }
}

/// One OChart timeframe mapped to the venue interval code and production mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntervalSupport {
    timeframe: Timeframe,
    venue_interval: String,
    mode: IntervalMode,
}

impl IntervalSupport {
    /// OChart timeframe described by this mapping.
    pub const fn timeframe(&self) -> Timeframe {
        self.timeframe
    }

    /// Venue interval code requested for history and subscribed for live updates.
    ///
    /// For a derived timeframe this is the base interval code (for example "1d" when
    /// weekly bars are aggregated from daily bars).
    pub fn venue_interval(&self) -> &str {
        &self.venue_interval
    }

    /// Whether the venue serves the timeframe natively or OChart aggregates it.
    pub const fn mode(&self) -> IntervalMode {
        self.mode
    }

    /// Whether the venue serves the timeframe natively.
    pub const fn is_native(&self) -> bool {
        self.mode.is_native()
    }

    /// OChart timeframe requested from the venue (the timeframe itself when native).
    pub const fn base_timeframe(&self) -> Timeframe {
        self.mode.base_timeframe(self.timeframe)
    }
}

/// How a venue exposes raw trades for tick bars (1T, 10T, custom <N>T).
///
/// Tick bars are built from individual trades, not candles, so tick timeframes are available
/// only for venues whose descriptor declares a supported trade feed. The variant records
/// honestly what history is reachable: none, live stream only, recent trades without paging,
/// or time-ranged history that can be paged backwards with an end-time cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TradeHistorySupport {
    /// The venue has no public trade feed; tick timeframes are disabled for it.
    None,
    /// Live trades stream over WebSocket, but no public REST trade history is available.
    StreamOnly,
    /// REST recent-trades endpoint returning the newest up to max_trades trades only;
    /// older history cannot be paged.
    Recent {
        /// Maximum trades accepted per request.
        max_trades: u32,
    },
    /// REST trade-history endpoint accepting an end-time cursor, returning up to
    /// max_trades trades per request and pageable backwards.
    TimeRange {
        /// Maximum trades accepted per request.
        max_trades: u32,
    },
}

impl TradeHistorySupport {
    /// Returns true when the venue publishes any trade feed (live stream or history).
    pub const fn is_supported(self) -> bool {
        !matches!(self, Self::None)
    }

    /// Returns true when the venue has a public REST trade-history endpoint.
    pub const fn supports_history(self) -> bool {
        matches!(self, Self::Recent { .. } | Self::TimeRange { .. })
    }

    /// Maximum trades accepted per history request, or None when history is unavailable.
    pub const fn max_trades(self) -> Option<u32> {
        match self {
            Self::Recent { max_trades } | Self::TimeRange { max_trades } => Some(max_trades),
            Self::None | Self::StreamOnly => None,
        }
    }

    /// Returns true when older trade history can be requested with an end-time cursor.
    pub const fn paginates(self) -> bool {
        matches!(self, Self::TimeRange { .. })
    }

    /// Returns true when the venue publishes a trade feed usable for tick bars.
    pub const fn supports_tick_bars(self) -> bool {
        self.is_supported()
    }

    /// Returns true when the venue publishes a trade feed usable for range bars.
    ///
    /// Range bars require raw trades and the symbol's minimum tick size; venues with
    /// `StreamOnly` can build only live forming/history-from-connection bars, and `Recent`
    /// venues cannot page older range history. See [`Self::paginates`].
    pub const fn supports_range_bars(self) -> bool {
        self.is_supported()
    }

    /// Returns true when a trade feed can be used to derive second candles when no native
    /// second candle endpoint is mapped.
    pub const fn supports_second_bars(self) -> bool {
        self.is_supported()
    }

    /// Short stable code used in docs and diagnostics.
    pub const fn code(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::StreamOnly => "stream-only",
            Self::Recent { .. } => "recent",
            Self::TimeRange { .. } => "time-range",
        }
    }
}

/// Source of the request budget recorded in a [RateLimitSpec].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateLimitBasis {
    /// Venue-published keyless budget recorded in the 2026-12-25 snapshot.
    Published,
    /// No venue-published budget was read in the snapshot. The spec carries only OChart's
    /// self-imposed client budget and reports no documented venue limits.
    UnpublishedFallback,
}

/// A venue's keyless request-budget metadata together with OChart's self-imposed limits.
///
/// A spec built with [RateLimitSpec::new] describes a venue-published budget
/// ([RateLimitBasis::Published]) and validates that the client rate and burst stay within it.
/// A spec built with [RateLimitSpec::unpublished] is an explicit fallback for venues whose
/// limits were not published in the snapshot ([RateLimitBasis::UnpublishedFallback]): every
/// documented getter returns None and only the conservative self-imposed client budget is
/// carried. Use [RateLimitSpec::basis] to display which case applies.
#[derive(Debug, Clone, PartialEq)]
pub struct RateLimitSpec {
    name: String,
    basis: RateLimitBasis,
    documented_requests: Option<u32>,
    documented_window_ms: Option<u64>,
    documented_burst: Option<f64>,
    client_rate_per_second: f64,
    client_burst: f64,
    note: String,
}

impl RateLimitSpec {
    /// Creates a spec for a venue-published keyless budget.
    ///
    /// The documented request count per window describes the venue budget; the client rate
    /// and burst must stay within it or construction fails.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when a value is empty, non-finite, zero, or the client budget
    /// exceeds the documented budget.
    pub fn new(
        name: impl Into<String>,
        documented_requests: u32,
        documented_window_ms: u64,
        documented_burst: f64,
        client_rate_per_second: f64,
        client_burst: f64,
        note: impl Into<String>,
    ) -> Result<Self, AdapterError> {
        let spec = Self {
            name: name.into(),
            basis: RateLimitBasis::Published,
            documented_requests: Some(documented_requests),
            documented_window_ms: Some(documented_window_ms),
            documented_burst: Some(documented_burst),
            client_rate_per_second,
            client_burst,
            note: note.into(),
        };
        spec.validate()?;
        Ok(spec)
    }

    /// Creates an explicit fallback spec for a venue without a published budget in the snapshot.
    ///
    /// No documented requests, window or burst are synthesized: the documented getters return
    /// None and [RateLimitSpec::within_documented_limits] is false. Only the self-imposed
    /// client rate and burst are stored and validated.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when the name or note is empty or the client budget is invalid.
    pub fn unpublished(
        name: impl Into<String>,
        client_rate_per_second: f64,
        client_burst: f64,
        note: impl Into<String>,
    ) -> Result<Self, AdapterError> {
        let spec = Self {
            name: name.into(),
            basis: RateLimitBasis::UnpublishedFallback,
            documented_requests: None,
            documented_window_ms: None,
            documented_burst: None,
            client_rate_per_second,
            client_burst,
            note: note.into(),
        };
        spec.validate()?;
        Ok(spec)
    }

    fn validate(&self) -> Result<(), AdapterError> {
        if self.name.trim().is_empty() {
            return Err(AdapterError::new("rate limit name must not be empty"));
        }
        if !self.client_rate_per_second.is_finite()
            || self.client_rate_per_second <= 0.0
            || !self.client_burst.is_finite()
            || self.client_burst < 1.0
        {
            return Err(AdapterError::new(format!(
                "rate limit '{}': client rate must be finite and positive and client burst at least 1",
                self.name
            )));
        }
        if self.note.trim().is_empty() {
            return Err(AdapterError::new(format!(
                "rate limit '{}': note must not be empty",
                self.name
            )));
        }
        match self.basis {
            RateLimitBasis::Published => {
                let (Some(documented_requests), Some(documented_window_ms), Some(documented_burst)) = (
                    self.documented_requests,
                    self.documented_window_ms,
                    self.documented_burst,
                ) else {
                    return Err(AdapterError::new(format!(
                        "rate limit '{}': published budget is missing documented figures",
                        self.name
                    )));
                };
                if documented_requests == 0 || documented_window_ms == 0 {
                    return Err(AdapterError::new(format!(
                        "rate limit '{}': documented requests and window must be positive",
                        self.name
                    )));
                }
                if !documented_burst.is_finite() || documented_burst < 1.0 {
                    return Err(AdapterError::new(format!(
                        "rate limit '{}': documented burst must be finite and at least 1",
                        self.name
                    )));
                }
                let documented_rate =
                    f64::from(documented_requests) * 1_000.0 / documented_window_ms as f64;
                if self.client_rate_per_second > documented_rate + 1e-9 {
                    return Err(AdapterError::new(format!(
                        "rate limit '{}': client rate {} req/s exceeds documented budget {} req/s",
                        self.name, self.client_rate_per_second, documented_rate
                    )));
                }
                if self.client_burst > documented_burst + 1e-9 {
                    return Err(AdapterError::new(format!(
                        "rate limit '{}': client burst {} exceeds documented budget burst {}",
                        self.name, self.client_burst, documented_burst
                    )));
                }
            }
            RateLimitBasis::UnpublishedFallback => {
                if self.documented_requests.is_some()
                    || self.documented_window_ms.is_some()
                    || self.documented_burst.is_some()
                {
                    return Err(AdapterError::new(format!(
                        "rate limit '{}': unpublished fallback must not carry documented figures",
                        self.name
                    )));
                }
            }
        }
        Ok(())
    }

    /// Name of the budget, for example "history" or "history-candles".
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the budget is a venue-published figure or an explicit unpublished fallback.
    pub const fn basis(&self) -> RateLimitBasis {
        self.basis
    }

    /// Returns true when the budget is a venue-published figure.
    pub const fn is_published(&self) -> bool {
        matches!(self.basis, RateLimitBasis::Published)
    }

    /// Venue-published requests granted per window, or None for an unpublished fallback.
    pub const fn documented_requests(&self) -> Option<u32> {
        self.documented_requests
    }

    /// Venue-published window in milliseconds, or None for an unpublished fallback.
    pub const fn documented_window_ms(&self) -> Option<u64> {
        self.documented_window_ms
    }

    /// Venue-published burst capacity, or None for an unpublished fallback.
    pub const fn documented_burst(&self) -> Option<f64> {
        self.documented_burst
    }

    /// Venue-published sustained rate in requests per second, or None for an unpublished fallback.
    pub fn documented_rate_per_second(&self) -> Option<f64> {
        match (self.documented_requests, self.documented_window_ms) {
            (Some(requests), Some(window)) if window > 0 => {
                Some(f64::from(requests) * 1_000.0 / window as f64)
            }
            _ => None,
        }
    }

    /// Self-imposed sustained rate in requests per second.
    pub const fn client_rate_per_second(&self) -> f64 {
        self.client_rate_per_second
    }

    /// Self-imposed burst capacity.
    pub const fn client_burst(&self) -> f64 {
        self.client_burst
    }

    /// Human-readable explanation of the budget and its source.
    pub fn note(&self) -> &str {
        &self.note
    }

    /// Returns true only for a published budget whose client configuration stays within it.
    ///
    /// Unpublished fallback specs have no documented venue limits and always return false.
    pub fn within_documented_limits(&self) -> bool {
        if self.basis != RateLimitBasis::Published {
            return false;
        }
        let (Some(documented_rate), Some(documented_burst)) =
            (self.documented_rate_per_second(), self.documented_burst)
        else {
            return false;
        };
        self.client_rate_per_second.is_finite()
            && self.client_rate_per_second > 0.0
            && self.client_rate_per_second <= documented_rate + 1e-9
            && self.client_burst.is_finite()
            && self.client_burst >= 1.0
            && self.client_burst <= documented_burst + 1e-9
    }

    /// Builds the token bucket used by the adapter for this budget.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when the configuration is not accepted by ochart-net.
    pub fn build_limiter(&self) -> Result<RateLimiter, AdapterError> {
        RateLimiter::new(self.client_rate_per_second, self.client_burst)
            .map_err(|error| AdapterError::new(format!("rate limit '{}': {error}", self.name)))
    }
}

/// Complete static description of one keyless venue adapter.
///
/// Built through [VenueDescriptor::builder], which validates that all eight OChart
/// timeframes are mapped exactly once and that attribution, terms and rate-limit metadata are
/// present.
#[derive(Debug, Clone, PartialEq)]
pub struct VenueDescriptor {
    id: String,
    venue_code: String,
    display_name: String,
    asset_class: AssetClass,
    exchange_type: ExchangeType,
    supports_history: bool,
    supports_live: bool,
    intervals: Vec<IntervalSupport>,
    session_calendar: SessionCalendar,
    history_note: String,
    trade_history: TradeHistorySupport,
    trade_history_note: String,
    rate_limits: Vec<RateLimitSpec>,
    terms_class: String,
    attribution_text: String,
    terms_snapshot_date: String,
    docs_url: String,
    local_use_notice: String,
    payload_notes: String,
}

impl VenueDescriptor {
    /// Starts building a descriptor for a venue.
    ///
    /// The id is the lowercase stable adapter id (for example "binance") and the venue code
    /// is the uppercase prefix used in SeriesKey values (for example "BINANCE").
    pub fn builder(
        id: impl Into<String>,
        venue_code: impl Into<String>,
        display_name: impl Into<String>,
        asset_class: AssetClass,
    ) -> VenueDescriptorBuilder {
        VenueDescriptorBuilder {
            id: id.into(),
            venue_code: venue_code.into(),
            display_name: display_name.into(),
            asset_class,
            exchange_type: ExchangeType::Centralized,
            supports_history: true,
            supports_live: true,
            intervals: Vec::new(),
            session_calendar: SessionCalendar::utc(),
            history_note: String::new(),
            trade_history: TradeHistorySupport::None,
            trade_history_note: String::new(),
            rate_limits: Vec::new(),
            terms_class: String::new(),
            attribution_text: String::new(),
            terms_snapshot_date: TERMS_SNAPSHOT_DATE.to_owned(),
            docs_url: String::new(),
            local_use_notice: KEYLESS_LOCAL_USE_NOTICE.to_owned(),
            payload_notes: String::new(),
        }
    }

    /// Stable lowercase adapter id, for example "binance".
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Uppercase venue code used as SeriesKey venue and in VENUE:SYMBOL labels.
    pub fn venue_code(&self) -> &str {
        &self.venue_code
    }

    /// Human-readable venue name shown in the UI and About dialog.
    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    /// Asset class served by the venue.
    pub const fn asset_class(&self) -> AssetClass {
        self.asset_class
    }

    /// Exchange type (centralised or decentralised venue).
    pub const fn exchange_type(&self) -> ExchangeType {
        self.exchange_type
    }

    /// Whether the adapter fetches REST history.
    pub const fn supports_history(&self) -> bool {
        self.supports_history
    }

    /// Whether the adapter subscribes to live WebSocket updates.
    pub const fn supports_live(&self) -> bool {
        self.supports_live
    }

    /// OChart timeframes supported by the adapter in ascending duration order.
    pub fn intervals(&self) -> &[IntervalSupport] {
        &self.intervals
    }

    /// Exchange session calendar used to align aggregated candle boundaries.
    ///
    /// Defaults to [`SessionCalendar::utc`] (UTC midnight open, Monday-start calendar weeks);
    /// venues whose native daily/weekly candles open at a different UTC minute or weekday set
    /// their observed session calendar explicitly. Stored bar times remain UTC epoch ms.
    pub const fn session_calendar(&self) -> SessionCalendar {
        self.session_calendar
    }

    /// Returns the interval mapping for a timeframe, when supported.
    pub fn interval(&self, timeframe: Timeframe) -> Option<&IntervalSupport> {
        self.intervals
            .iter()
            .find(|support| support.timeframe == timeframe)
    }

    /// Returns a deterministic derived candle mapping for an extended time timeframe.
    ///
    /// Any time timeframe outside the eight explicitly mapped legacy intervals is aggregated
    /// from the venue's coarsest suitable native mapped candle base and reported as
    /// [`IntervalMode::Derived`]. Tick, range and trade-derived second timeframes have no
    /// candle mapping and are described by [`Self::trade_history`] and
    /// [`Self::extended_interval_source`] instead.
    pub fn derived_interval(&self, timeframe: Timeframe) -> Option<IntervalSupport> {
        let ExtendedIntervalSource::Candle { base } = self.extended_interval_source(timeframe)
        else {
            return None;
        };
        let base_interval = self
            .intervals
            .iter()
            .find(|support| support.timeframe == base)?;
        Some(IntervalSupport {
            timeframe,
            venue_interval: base_interval.venue_interval.clone(),
            mode: IntervalMode::Derived { base },
        })
    }

    /// Honest source capability for any OChart timeframe, including custom intervals.
    pub fn extended_interval_source(&self, timeframe: Timeframe) -> ExtendedIntervalSource {
        if self
            .intervals
            .iter()
            .any(|support| support.timeframe == timeframe)
        {
            return ExtendedIntervalSource::Candle { base: timeframe };
        }
        if timeframe.is_tick() || timeframe.is_range() || timeframe.is_seconds() {
            return if self.trade_history.is_supported() {
                ExtendedIntervalSource::Trades
            } else {
                ExtendedIntervalSource::Unsupported
            };
        }
        let Some(target_duration) = timeframe.duration_ms() else {
            return ExtendedIntervalSource::Unsupported;
        };
        // Choose the coarsest *native* mapped base whose nominal duration divides the target:
        // that minimizes source bars per target bar and maximizes reachable history within the
        // venue's base-bar cap (2h from 1h, 3M/6M/12M from 1d where the venue serves daily
        // candles). Never fall back to 1m for months, which would need >100k contiguous bars.
        let native = self
            .intervals
            .iter()
            .filter(|support| support.mode.is_native());
        let divisible = native
            .clone()
            .filter(|support| {
                support
                    .timeframe
                    .duration_ms()
                    .is_some_and(|base_duration| {
                        base_duration > 0
                            && base_duration < target_duration
                            && target_duration % base_duration == 0
                    })
            })
            .max_by_key(|support| support.timeframe.duration_ms());
        let base = divisible
            .or_else(|| {
                native
                    .filter(|support| {
                        support.timeframe.duration_ms().is_some_and(|duration| {
                            duration > 0 && duration <= 86_400_000 && duration < target_duration
                        })
                    })
                    .max_by_key(|support| support.timeframe.duration_ms())
            })
            .map(|support| support.timeframe);
        match base {
            Some(base) => ExtendedIntervalSource::Candle { base },
            None => ExtendedIntervalSource::Unsupported,
        }
    }

    /// Whether the venue publishes a trade feed for tick and range bars.
    pub const fn supports_trade_bars(&self) -> bool {
        self.trade_history.is_supported()
    }

    /// Whether the venue publishes a trade feed for tick bars (`<N>T`).
    pub const fn supports_tick_bars(&self) -> bool {
        self.trade_history.supports_tick_bars()
    }

    /// Whether the venue publishes a trade feed for range bars (`<N>R`).
    pub const fn supports_range_bars(&self) -> bool {
        self.trade_history.supports_range_bars()
    }

    /// Whether second intervals (`<N>s`) are available natively or from the venue's trade feed.
    pub const fn supports_seconds(&self) -> bool {
        self.trade_history.supports_second_bars()
    }

    /// Human-readable description of history depth, paging and hard caps.
    pub fn history_note(&self) -> &str {
        &self.history_note
    }

    /// How the venue exposes raw trades for tick bars; TradeHistorySupport::None when tick
    /// timeframes are disabled for the venue.
    pub const fn trade_history(&self) -> TradeHistorySupport {
        self.trade_history
    }

    /// Human-readable description of the venue trade feed, history depth and paging limits.
    pub fn trade_history_note(&self) -> &str {
        &self.trade_history_note
    }

    /// Whether the venue publishes a trade feed that can build tick bars.
    pub const fn supports_trades(&self) -> bool {
        self.trade_history.is_supported()
    }

    /// Documented and self-imposed rate-limit budgets.
    pub fn rate_limits(&self) -> &[RateLimitSpec] {
        &self.rate_limits
    }

    /// Returns the first rate-limit spec, used for the history token bucket.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when the descriptor has no rate-limit metadata.
    pub fn primary_rate_limit(&self) -> Result<&RateLimitSpec, AdapterError> {
        self.rate_limits.first().ok_or_else(|| {
            AdapterError::new(format!(
                "{}: descriptor has no rate-limit metadata",
                self.id
            ))
        })
    }

    /// Terms classification recorded in the 2026-12-25 snapshot.
    pub fn terms_class(&self) -> &str {
        &self.terms_class
    }

    /// Attribution text shown wherever venue data appears.
    pub fn attribution_text(&self) -> &str {
        &self.attribution_text
    }

    /// Date the terms, limits and endpoints metadata was recorded (YYYY-MM-DD).
    pub fn terms_snapshot_date(&self) -> &str {
        &self.terms_snapshot_date
    }

    /// Link to the venue's public API documentation.
    pub fn docs_url(&self) -> &str {
        &self.docs_url
    }

    /// Plain-language local-use notice shown with the venue data.
    pub fn local_use_notice(&self) -> &str {
        &self.local_use_notice
    }

    /// Venue payload quirks, alignment notes and live-derivation behaviour.
    pub fn payload_notes(&self) -> &str {
        &self.payload_notes
    }
}

/// Builder for [VenueDescriptor].
#[derive(Debug, Clone)]
pub struct VenueDescriptorBuilder {
    id: String,
    venue_code: String,
    display_name: String,
    asset_class: AssetClass,
    exchange_type: ExchangeType,
    supports_history: bool,
    supports_live: bool,
    intervals: Vec<IntervalSupport>,
    session_calendar: SessionCalendar,
    history_note: String,
    trade_history: TradeHistorySupport,
    trade_history_note: String,
    rate_limits: Vec<RateLimitSpec>,
    terms_class: String,
    attribution_text: String,
    terms_snapshot_date: String,
    docs_url: String,
    local_use_notice: String,
    payload_notes: String,
}

impl VenueDescriptorBuilder {
    /// Sets the exchange type (defaults to [ExchangeType::Centralized]).
    pub fn exchange_type(mut self, exchange_type: ExchangeType) -> Self {
        self.exchange_type = exchange_type;
        self
    }

    /// Sets whether the adapter fetches history (defaults to true).
    pub fn supports_history(mut self, supports: bool) -> Self {
        self.supports_history = supports;
        self
    }

    /// Sets whether the adapter supports live WebSocket updates (defaults to true).
    pub fn supports_live(mut self, supports: bool) -> Self {
        self.supports_live = supports;
        self
    }

    /// Adds an OChart timeframe mapping.
    pub fn interval(
        mut self,
        timeframe: Timeframe,
        venue_interval: impl Into<String>,
        mode: IntervalMode,
    ) -> Self {
        self.intervals.push(IntervalSupport {
            timeframe,
            venue_interval: venue_interval.into(),
            mode,
        });
        self
    }

    /// Sets the exchange session calendar used for aligned candle aggregation.
    pub fn session_calendar(mut self, session: SessionCalendar) -> Self {
        self.session_calendar = session;
        self
    }

    /// Sets the history depth, paging and cap notes.
    pub fn history_note(mut self, note: impl Into<String>) -> Self {
        self.history_note = note.into();
        self
    }

    /// Declares the venue trade feed used for tick timeframes and records its honest
    /// coverage, limits and paging behaviour. Defaults to TradeHistorySupport::None with
    /// no note.
    pub fn trade_feed(mut self, support: TradeHistorySupport, note: impl Into<String>) -> Self {
        self.trade_history = support;
        self.trade_history_note = note.into();
        self
    }

    /// Adds a documented rate-limit budget.
    pub fn rate_limit(mut self, spec: RateLimitSpec) -> Self {
        self.rate_limits.push(spec);
        self
    }

    /// Sets the terms classification.
    pub fn terms_class(mut self, terms_class: impl Into<String>) -> Self {
        self.terms_class = terms_class.into();
        self
    }

    /// Sets the attribution text.
    pub fn attribution_text(mut self, attribution: impl Into<String>) -> Self {
        self.attribution_text = attribution.into();
        self
    }

    /// Sets the terms snapshot date (YYYY-MM-DD).
    pub fn terms_snapshot_date(mut self, date: impl Into<String>) -> Self {
        self.terms_snapshot_date = date.into();
        self
    }

    /// Sets the venue API documentation URL.
    pub fn docs_url(mut self, url: impl Into<String>) -> Self {
        self.docs_url = url.into();
        self
    }

    /// Overrides the default keyless local-use notice.
    pub fn local_use_notice(mut self, notice: impl Into<String>) -> Self {
        self.local_use_notice = notice.into();
        self
    }

    /// Sets the venue payload and alignment notes.
    pub fn payload_notes(mut self, notes: impl Into<String>) -> Self {
        self.payload_notes = notes.into();
        self
    }

    /// Validates and builds the descriptor.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when identifiers, metadata or URL are invalid, when the
    /// eight OChart timeframes are not each mapped exactly once, or when a rate limit is
    /// missing or invalid.
    pub fn build(mut self) -> Result<VenueDescriptor, AdapterError> {
        validate_id(&self.id)?;
        if self.venue_code.is_empty()
            || !self
                .venue_code
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        {
            return Err(AdapterError::new(format!(
                "{}: venue code must be non-empty uppercase ASCII letters and digits",
                self.id
            )));
        }
        if self.display_name.trim().is_empty() {
            return Err(AdapterError::new(format!(
                "{}: display name must not be empty",
                self.id
            )));
        }
        for (field, value) in [
            ("history note", self.history_note.as_str()),
            ("terms class", self.terms_class.as_str()),
            ("attribution text", self.attribution_text.as_str()),
            ("local-use notice", self.local_use_notice.as_str()),
            ("payload notes", self.payload_notes.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(AdapterError::new(format!(
                    "{}: {field} must not be empty",
                    self.id
                )));
            }
        }
        validate_snapshot_date(&self.id, &self.terms_snapshot_date)?;
        if !self.docs_url.starts_with("https://") || self.docs_url.len() < 10 {
            return Err(AdapterError::new(format!(
                "{}: docs URL must be an https:// URL",
                self.id
            )));
        }
        if self.rate_limits.is_empty() {
            return Err(AdapterError::new(format!(
                "{}: at least one rate-limit spec is required",
                self.id
            )));
        }
        for spec in &self.rate_limits {
            spec.validate()?;
        }
        match self.trade_history {
            TradeHistorySupport::None | TradeHistorySupport::StreamOnly => {}
            TradeHistorySupport::Recent { max_trades }
            | TradeHistorySupport::TimeRange { max_trades } => {
                if max_trades == 0 || max_trades > 10_000 {
                    return Err(AdapterError::new(format!(
                        "{}: trade-history max_trades must be between 1 and 10,000",
                        self.id
                    )));
                }
            }
        }
        if self.trade_history.is_supported() && self.trade_history_note.trim().is_empty() {
            return Err(AdapterError::new(format!(
                "{}: trade-history note must not be empty when a trade feed is declared",
                self.id
            )));
        }
        validate_intervals(&self.id, &mut self.intervals)?;
        let mut intervals = self.intervals;
        intervals.sort_by_key(|support| support.timeframe);
        Ok(VenueDescriptor {
            id: self.id,
            venue_code: self.venue_code,
            display_name: self.display_name,
            asset_class: self.asset_class,
            exchange_type: self.exchange_type,
            supports_history: self.supports_history,
            supports_live: self.supports_live,
            intervals,
            session_calendar: self.session_calendar,
            history_note: self.history_note,
            trade_history: self.trade_history,
            trade_history_note: self.trade_history_note,
            rate_limits: self.rate_limits,
            terms_class: self.terms_class,
            attribution_text: self.attribution_text,
            terms_snapshot_date: self.terms_snapshot_date,
            docs_url: self.docs_url,
            local_use_notice: self.local_use_notice,
            payload_notes: self.payload_notes,
        })
    }
}

fn validate_id(id: &str) -> Result<(), AdapterError> {
    let valid = !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if valid {
        Ok(())
    } else {
        Err(AdapterError::new(
            "adapter id must use lowercase ASCII letters, digits and '-'",
        ))
    }
}

fn validate_snapshot_date(id: &str, date: &str) -> Result<(), AdapterError> {
    let bytes = date.as_bytes();
    let shaped = bytes.len() == 10
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..].iter().all(u8::is_ascii_digit);
    if !shaped {
        return Err(AdapterError::new(format!(
            "{id}: terms snapshot date must use YYYY-MM-DD"
        )));
    }
    let month = date[5..7].parse::<u32>().unwrap_or(0);
    let day = date[8..10].parse::<u32>().unwrap_or(0);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err(AdapterError::new(format!(
            "{id}: terms snapshot date is out of range"
        )));
    }
    Ok(())
}

fn validate_intervals(id: &str, intervals: &mut [IntervalSupport]) -> Result<(), AdapterError> {
    if intervals.len() != Timeframe::ALL.len() {
        return Err(AdapterError::new(format!(
            "{id}: descriptor must map all {} OChart timeframes (got {})",
            Timeframe::ALL.len(),
            intervals.len()
        )));
    }
    intervals.sort_by_key(|support| support.timeframe);
    for (support, expected) in intervals.iter().zip(Timeframe::ALL) {
        if support.timeframe != expected {
            return Err(AdapterError::new(format!(
                "{id}: timeframes must each be mapped exactly once (missing or duplicate {})",
                expected.code()
            )));
        }
        let venue_interval = support.venue_interval.trim();
        if venue_interval.is_empty()
            || venue_interval.len() > 32
            || venue_interval
                .chars()
                .any(|character| character.is_whitespace() || character.is_control())
        {
            return Err(AdapterError::new(format!(
                "{id}: venue interval for {} is invalid",
                support.timeframe.code()
            )));
        }
        if let IntervalMode::Derived { base } = support.mode {
            let (Some(base_duration), Some(target_duration)) =
                (base.duration_ms(), support.timeframe.duration_ms())
            else {
                return Err(AdapterError::new(format!(
                    "{id}: tick timeframes cannot be derived from candle timeframes"
                )));
            };
            if base_duration >= target_duration || target_duration % base_duration != 0 {
                return Err(AdapterError::new(format!(
                    "{id}: {} cannot be derived from {}",
                    support.timeframe.code(),
                    base.code()
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> RateLimitSpec {
        RateLimitSpec::new("history", 60, 60_000, 10.0, 1.0, 3.0, "unit test budget")
            .expect("valid spec")
    }

    fn full_builder() -> VenueDescriptorBuilder {
        let mut builder =
            VenueDescriptor::builder("demo", "DEMO", "Demo Venue", AssetClass::Crypto)
                .history_note("720 bars depth cap")
                .rate_limit(spec())
                .terms_class("personal local use")
                .attribution_text("Demo Venue data")
                .docs_url("https://example.invalid/api")
                .payload_notes("unit test payload");
        for timeframe in Timeframe::ALL {
            builder = builder.interval(timeframe, "1m", IntervalMode::Native);
        }
        builder
    }

    #[test]
    fn builder_validates_and_exposes_metadata() {
        let descriptor = full_builder().build().expect("valid descriptor");
        assert_eq!(descriptor.id(), "demo");
        assert_eq!(descriptor.venue_code(), "DEMO");
        assert_eq!(descriptor.display_name(), "Demo Venue");
        assert_eq!(descriptor.asset_class(), AssetClass::Crypto);
        assert_eq!(descriptor.asset_class().as_str(), "crypto");
        assert!(descriptor.supports_history());
        assert!(descriptor.supports_live());
        assert_eq!(descriptor.intervals().len(), Timeframe::ALL.len());
        assert_eq!(
            descriptor
                .interval(Timeframe::M5)
                .expect("mapped")
                .timeframe(),
            Timeframe::M5
        );
        assert_eq!(descriptor.history_note(), "720 bars depth cap");
        assert_eq!(descriptor.rate_limits().len(), 1);
        assert_eq!(
            descriptor.primary_rate_limit().expect("primary").name(),
            "history"
        );
        assert_eq!(descriptor.terms_class(), "personal local use");
        assert_eq!(descriptor.attribution_text(), "Demo Venue data");
        assert_eq!(descriptor.terms_snapshot_date(), TERMS_SNAPSHOT_DATE);
        assert_eq!(descriptor.docs_url(), "https://example.invalid/api");
        assert!(
            descriptor
                .local_use_notice()
                .contains("private local OChart")
        );
        assert_eq!(descriptor.payload_notes(), "unit test payload");
    }

    #[test]
    fn builder_rejects_missing_or_duplicate_timeframes() {
        let mut builder = VenueDescriptor::builder("demo", "DEMO", "Demo", AssetClass::Crypto)
            .history_note("note")
            .rate_limit(spec())
            .terms_class("terms")
            .attribution_text("attribution")
            .docs_url("https://example.invalid/api")
            .payload_notes("payload");
        for timeframe in Timeframe::ALL[..7].iter().copied() {
            builder = builder.interval(timeframe, "1m", IntervalMode::Native);
        }
        let error = builder.build().expect_err("missing timeframe");
        assert!(error.message().contains("all 8"), "{}", error.message());

        let mut duplicate = full_builder();
        duplicate.intervals[0] = IntervalSupport {
            timeframe: Timeframe::M5,
            venue_interval: "1m".to_owned(),
            mode: IntervalMode::Native,
        };
        let error = duplicate.build().expect_err("duplicate and missing");
        assert!(
            error.message().contains("exactly once"),
            "{}",
            error.message()
        );
    }

    #[test]
    fn builder_rejects_invalid_metadata_and_derived_pairs() {
        let mut bad_id = full_builder();
        bad_id.id = "Bad_ID".to_owned();
        assert!(
            bad_id
                .build()
                .expect_err("bad id")
                .message()
                .contains("lowercase")
        );
        assert!(
            full_builder()
                .terms_snapshot_date("2026/12/25")
                .build()
                .expect_err("bad date")
                .message()
                .contains("YYYY-MM-DD")
        );
        assert!(
            full_builder()
                .terms_snapshot_date("2026-13-01")
                .build()
                .expect_err("bad month")
                .message()
                .contains("out of range")
        );
        assert!(
            full_builder()
                .docs_url("http://example.invalid")
                .build()
                .expect_err("not https")
                .message()
                .contains("https://")
        );
        assert!(
            full_builder()
                .attribution_text("  ")
                .build()
                .expect_err("empty attribution")
                .message()
                .contains("attribution")
        );

        let mut derived_bad = VenueDescriptor::builder("demo", "DEMO", "Demo", AssetClass::Crypto)
            .history_note("n")
            .rate_limit(spec())
            .terms_class("t")
            .attribution_text("a")
            .docs_url("https://example.invalid")
            .payload_notes("p");
        for timeframe in Timeframe::ALL {
            let mode = if timeframe == Timeframe::M5 {
                IntervalMode::Derived {
                    base: Timeframe::H1,
                }
            } else {
                IntervalMode::Native
            };
            derived_bad = derived_bad.interval(timeframe, "1m", mode);
        }
        assert!(
            derived_bad
                .build()
                .expect_err("invalid derived pair")
                .message()
                .contains("cannot be derived")
        );

        let mut no_limits = full_builder();
        no_limits.rate_limits.clear();
        assert!(
            no_limits
                .build()
                .expect_err("no rate limits")
                .message()
                .contains("rate-limit")
        );
    }

    #[test]
    fn rate_limit_spec_enforces_published_budget_and_marks_unpublished_fallbacks() {
        let spec = spec();
        assert_eq!(spec.basis(), RateLimitBasis::Published);
        assert!(spec.is_published());
        assert!(spec.within_documented_limits());
        assert_eq!(spec.documented_requests(), Some(60));
        assert_eq!(spec.documented_window_ms(), Some(60_000));
        assert_eq!(spec.documented_burst(), Some(10.0));
        assert!((spec.documented_rate_per_second().expect("published rate") - 1.0).abs() < 1e-12);
        assert!(spec.build_limiter().is_ok());
        assert_eq!(spec.note(), "unit test budget");

        assert!(
            RateLimitSpec::new("history", 10, 1_000, 5.0, 11.0, 1.0, "too fast")
                .expect_err("client rate above documented")
                .message()
                .contains("exceeds documented budget")
        );
        assert!(
            RateLimitSpec::new("history", 10, 1_000, 2.0, 1.0, 3.0, "burst")
                .expect_err("burst above documented")
                .message()
                .contains("exceeds documented budget")
        );
        assert!(RateLimitSpec::new("", 10, 1_000, 2.0, 1.0, 1.0, "x").is_err());
        assert!(RateLimitSpec::new("x", 0, 1_000, 2.0, 1.0, 1.0, "x").is_err());
        assert!(RateLimitSpec::new("x", 10, 1_000, f64::NAN, 1.0, 1.0, "x").is_err());
        assert!(RateLimitSpec::new("x", 10, 1_000, 2.0, 0.0, 1.0, "x").is_err());
        assert!(RateLimitSpec::new("x", 10, 1_000, 2.0, 1.0, 1.0, " ").is_err());

        let fallback = RateLimitSpec::unpublished("history", 1.5, 3.0, "no published REST limit")
            .expect("valid fallback");
        assert_eq!(fallback.basis(), RateLimitBasis::UnpublishedFallback);
        assert!(!fallback.is_published());
        assert_eq!(fallback.documented_requests(), None);
        assert_eq!(fallback.documented_window_ms(), None);
        assert_eq!(fallback.documented_burst(), None);
        assert_eq!(fallback.documented_rate_per_second(), None);
        assert!(!fallback.within_documented_limits());
        assert_eq!(fallback.client_rate_per_second(), 1.5);
        assert_eq!(fallback.client_burst(), 3.0);
        assert!(fallback.build_limiter().is_ok());
        assert_eq!(fallback.name(), "history");
        assert_eq!(fallback.note(), "no published REST limit");
        assert!(RateLimitSpec::unpublished("x", 0.0, 1.0, "n").is_err());
        assert!(RateLimitSpec::unpublished("x", 1.0, 0.5, "n").is_err());
        assert!(RateLimitSpec::unpublished("x", f64::NAN, 1.0, "n").is_err());
        assert!(RateLimitSpec::unpublished("x", 1.0, 1.0, " ").is_err());
        assert!(RateLimitSpec::unpublished("", 1.0, 1.0, "n").is_err());
    }

    #[test]
    fn interval_mode_helpers() {
        assert!(IntervalMode::Native.is_native());
        assert_eq!(
            IntervalMode::Native.base_timeframe(Timeframe::H4),
            Timeframe::H4
        );
        let derived = IntervalMode::Derived {
            base: Timeframe::H1,
        };
        assert!(!derived.is_native());
        assert_eq!(derived.base_timeframe(Timeframe::H4), Timeframe::H1);
    }

    #[test]
    fn trade_feed_builder_records_support_and_requires_note() {
        let descriptor = full_builder()
            .trade_feed(
                TradeHistorySupport::TimeRange { max_trades: 1_000 },
                "aggTrades paged by endTime",
            )
            .build()
            .expect("trade descriptor");
        assert_eq!(
            descriptor.trade_history(),
            TradeHistorySupport::TimeRange { max_trades: 1_000 }
        );
        assert!(descriptor.supports_trades());
        assert_eq!(
            descriptor.trade_history_note(),
            "aggTrades paged by endTime"
        );
        let plain = full_builder().build().expect("plain descriptor");
        assert_eq!(plain.trade_history(), TradeHistorySupport::None);
        assert!(!plain.supports_trades());
        assert_eq!(plain.trade_history_note(), "");
        assert!(
            full_builder()
                .trade_feed(TradeHistorySupport::StreamOnly, "  ")
                .build()
                .expect_err("empty note")
                .message()
                .contains("trade-history note")
        );
        assert!(
            full_builder()
                .trade_feed(TradeHistorySupport::Recent { max_trades: 0 }, "x")
                .build()
                .expect_err("zero cap")
                .message()
                .contains("max_trades")
        );
        assert!(
            full_builder()
                .trade_feed(TradeHistorySupport::TimeRange { max_trades: 10_001 }, "x")
                .build()
                .expect_err("too large")
                .message()
                .contains("max_trades")
        );
        assert_eq!(TradeHistorySupport::None.code(), "none");
        assert_eq!(TradeHistorySupport::StreamOnly.code(), "stream-only");
        assert_eq!(
            TradeHistorySupport::Recent { max_trades: 5 }.code(),
            "recent"
        );
        assert_eq!(
            TradeHistorySupport::TimeRange { max_trades: 5 }.code(),
            "time-range"
        );
        assert!(!TradeHistorySupport::None.is_supported());
        assert!(!TradeHistorySupport::StreamOnly.supports_history());
        assert!(!TradeHistorySupport::StreamOnly.paginates());
        assert!(!TradeHistorySupport::Recent { max_trades: 5 }.paginates());
        assert!(TradeHistorySupport::Recent { max_trades: 5 }.supports_history());
        assert!(TradeHistorySupport::TimeRange { max_trades: 5 }.paginates());
        assert_eq!(TradeHistorySupport::StreamOnly.max_trades(), None);
        assert_eq!(
            TradeHistorySupport::Recent { max_trades: 5 }.max_trades(),
            Some(5)
        );
    }

    #[test]
    fn exchange_type_defaults_to_centralized_and_declares_dex_override() {
        let centralized = VenueDescriptor::builder("test", "TEST", "Test", AssetClass::Crypto)
            .exchange_type(ExchangeType::Centralized);
        assert_eq!(ExchangeType::Centralized.label(), "CEX");
        assert_eq!(ExchangeType::Decentralized.label(), "DEX");
        assert_eq!(ExchangeType::Decentralized.id(), "dex");
        assert_eq!(centralized.exchange_type, ExchangeType::Centralized);
        let builder = VenueDescriptor::builder("test", "TEST", "Test", AssetClass::Crypto)
            .exchange_type(ExchangeType::Decentralized);
        assert_eq!(builder.exchange_type, ExchangeType::Decentralized);
        use crate::adapter::VenueAdapter;
        assert_eq!(
            crate::hyperliquid::HyperliquidAdapter::new()
                .expect("hyperliquid")
                .descriptor()
                .exchange_type(),
            ExchangeType::Decentralized
        );
    }
}
