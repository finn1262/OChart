//! Shared history-pagination loop, request throttling and endpoint validation.

use std::collections::BTreeMap;
use std::sync::Mutex;

use ochart_core::{BarUpdate, ClosedBar, FormingBar, SeriesKey, Time, Timeframe, Trade};
use ochart_net::{
    CancelToken, HttpClient, HttpRequest, RateLimiter, SystemClock, SystemWaiter, Url, UrlScheme,
};
use ochart_sdk::AdapterError;

use crate::adapter::VenueAdapter;
use crate::descriptor::RateLimitSpec;
use crate::parse::{MAX_HISTORY_BODY_BYTES, adapter_error, now_ms};

/// Hard bound on paginated history requests per fetch_history call.
pub const MAX_FETCH_PAGES: usize = 128;

/// Timeout for one history HTTP request, in milliseconds.
pub const HISTORY_TIMEOUT_MS: u64 = 20_000;

/// Maximum redirects followed by a history request.
pub const HISTORY_MAX_REDIRECTS: u8 = 2;

/// Token bucket shared by all history requests of one adapter instance.
pub(crate) struct HistoryThrottle {
    id: &'static str,
    limiter: Mutex<RateLimiter>,
}

impl HistoryThrottle {
    pub fn new(id: &'static str, spec: &RateLimitSpec) -> Result<Self, AdapterError> {
        let limiter = spec.build_limiter()?;
        Ok(Self {
            id,
            limiter: Mutex::new(limiter),
        })
    }

    /// Waits for one request token, honouring cancellation.
    pub fn acquire(&self, cancel: &CancelToken) -> Result<(), AdapterError> {
        if cancel.is_cancelled() {
            return Err(adapter_error(self.id, "request was cancelled"));
        }
        let mut limiter = self
            .limiter
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut waiter = SystemWaiter;
        limiter
            .acquire(&SystemClock, &mut waiter, cancel)
            .map_err(|error| adapter_error(self.id, format!("rate limiter: {error}")))
    }
}

/// Validates an HTTP(S) REST base URL and returns it without a trailing slash.
pub(crate) fn validate_rest_base(
    base: &str,
    adapter: &'static str,
) -> Result<String, AdapterError> {
    let trimmed = base.trim().trim_end_matches('/');
    let url = Url::parse(trimmed)
        .map_err(|error| adapter_error(adapter, format!("invalid REST base URL: {error}")))?;
    if !matches!(url.scheme, UrlScheme::Http | UrlScheme::Https) {
        return Err(adapter_error(
            adapter,
            "REST base URL must use http:// or https://",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validates a WS(S) base URL and returns it without a trailing slash.
pub(crate) fn validate_ws_base(base: &str, adapter: &'static str) -> Result<String, AdapterError> {
    let trimmed = base.trim().trim_end_matches('/');
    let url = Url::parse(trimmed)
        .map_err(|error| adapter_error(adapter, format!("invalid WebSocket base URL: {error}")))?;
    if !matches!(url.scheme, UrlScheme::Ws | UrlScheme::Wss) {
        return Err(adapter_error(
            adapter,
            "WebSocket base URL must use ws:// or wss://",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Parses a constructed endpoint URL.
pub(crate) fn endpoint_url(
    text: String,
    adapter: &'static str,
    context: &str,
) -> Result<Url, AdapterError> {
    Url::parse(&text).map_err(|error| {
        adapter_error(
            adapter,
            format!("{context}: invalid URL '{}': {error}", redact_url(&text)),
        )
    })
}

fn redact_url(text: &str) -> &str {
    // Endpoints are keyless and built by the adapter; avoid echoing query values in errors.
    text.split('?').next().unwrap_or("/")
}

/// Wraps a history URL in a bounded GET request.
pub(crate) fn history_get(url: Url, _adapter: &'static str) -> HttpRequest {
    HttpRequest::get(url)
        .with_timeout_ms(HISTORY_TIMEOUT_MS)
        .with_max_redirects(HISTORY_MAX_REDIRECTS)
        .with_max_response_bytes(MAX_HISTORY_BODY_BYTES)
}

/// Wraps a history URL and JSON body in a bounded POST request.
pub(crate) fn history_post(url: Url, body: Vec<u8>, _adapter: &'static str) -> HttpRequest {
    HttpRequest::post(url, body)
        .with_header("Content-Type", "application/json")
        .with_timeout_ms(HISTORY_TIMEOUT_MS)
        .with_max_redirects(HISTORY_MAX_REDIRECTS)
        .with_max_response_bytes(MAX_HISTORY_BODY_BYTES)
}

/// Computes how many base-timeframe bars one history request should ask for.
///
/// Native timeframes ask for limit + 1 bars (one slot for the bucket containing the cutoff).
/// Derived timeframes ask for limit * ratio + ratio bars so a partial trailing target bucket
/// cannot starve the requested count. The count is clamped to the venue page size.
pub(crate) fn page_base_count(
    limit: usize,
    base_tf: Timeframe,
    target_tf: Timeframe,
    page_max: usize,
) -> usize {
    let ratio = if base_tf == target_tf {
        1usize
    } else {
        let base_ms = base_tf.duration_ms().unwrap_or(0);
        let target_ms = target_tf.duration_ms().unwrap_or(0);
        if base_ms <= 0 || target_ms < base_ms {
            return 1;
        }
        let ratio = usize::try_from(target_ms / base_ms).unwrap_or(usize::MAX);
        ratio.max(1)
    };
    let base_want = if ratio > 1 {
        limit.saturating_mul(ratio).saturating_add(ratio)
    } else {
        limit
    };
    base_want.saturating_add(1).clamp(1, page_max.max(1))
}

/// Default fetch_history implementation shared by every adapter.
///
/// Pages backwards from the as-of cutoff (explicit end time or current UTC time) until
/// the requested number of closed bars is collected or the venue has no older data. Bars
/// whose bucket ends at or before the cutoff are returned as Closed; the bucket containing
/// the cutoff is returned as Forming when the venue returned it. Venue-flagged forming bars
/// never become closed history.
pub(crate) fn fetch_history(
    adapter: &dyn VenueAdapter,
    client: &HttpClient,
    series: &SeriesKey,
    limit: usize,
    end_time: Option<Time>,
    cancel: &CancelToken,
) -> Result<Vec<BarUpdate>, AdapterError> {
    adapter.validate_series(series)?;
    let id = adapter.descriptor().id();
    let timeframe = series.timeframe();
    let Some(duration) = timeframe.duration_ms() else {
        return Err(AdapterError::new(format!(
            "{id}: candle history is not available for tick timeframe {}; use trade history",
            timeframe.code()
        )));
    };
    let cap = adapter.max_history_bars(timeframe);
    if limit > cap {
        return Err(AdapterError::new(format!(
            "{id}: requested {limit} bars for {} but this adapter can fetch at most {cap} bars for {}",
            series,
            timeframe.code()
        )));
    }
    if limit == 0 {
        return Ok(Vec::new());
    }
    let as_of = end_time.unwrap_or_else(now_ms);
    let session = adapter.session_calendar();
    let mut closed: BTreeMap<Time, ClosedBar> = BTreeMap::new();
    let mut forming: Option<FormingBar> = None;
    let mut cursor = as_of;
    let mut pages = 0usize;
    loop {
        if closed.len() >= limit {
            break;
        }
        if pages >= MAX_FETCH_PAGES {
            return Err(AdapterError::new(format!(
                "{id}: history pagination exceeded {MAX_FETCH_PAGES} pages"
            )));
        }
        let remaining = limit - closed.len();
        let request = adapter.history_request(series, remaining, Some(cursor))?;
        adapter.throttle_history_request(cancel)?;
        if cancel.is_cancelled() {
            return Err(AdapterError::new(format!(
                "{id}: history fetch was cancelled"
            )));
        }
        let response = client
            .send(&request, cancel)
            .map_err(|error| AdapterError::new(format!("{id}: history request failed: {error}")))?;
        if !(200..=299).contains(&response.status) {
            return Err(AdapterError::new(format!(
                "{id}: history request returned HTTP status {}",
                response.status
            )));
        }
        let updates = adapter.parse_history(series, &response.body)?;
        pages += 1;
        let mut earliest: Option<Time> = None;
        let mut added = 0usize;
        for update in updates {
            match update {
                BarUpdate::Closed(found_series, bar) => {
                    ensure_series(id, series, &found_series)?;
                    if bar.time() > as_of {
                        continue;
                    }
                    earliest = Some(earliest.map_or(bar.time(), |current| current.min(bar.time())));
                    let (bucket_start, bucket_end) = timeframe
                        .bucket_bounds_with_session(bar.time(), &session)
                        .filter(|(start, end)| end - start == duration)
                        .ok_or_else(|| AdapterError::new(format!("{id}: bar time overflows")))?;
                    if bucket_start != bar.time() {
                        return Err(AdapterError::new(format!(
                            "{id}: venue returned a {} bar at {} that is not aligned to the exchange session calendar",
                            timeframe.code(),
                            bar.time()
                        )));
                    }
                    if bucket_end <= as_of {
                        if let std::collections::btree_map::Entry::Vacant(entry) =
                            closed.entry(bar.time())
                        {
                            entry.insert(bar);
                            added += 1;
                        }
                    } else {
                        let provisional = FormingBar::new(
                            bar.time(),
                            bar.open(),
                            bar.high(),
                            bar.low(),
                            bar.close(),
                            bar.volume(),
                        )
                        .map_err(|error| {
                            AdapterError::new(format!("{id}: invalid forming bar: {error}"))
                        })?;
                        if forming
                            .as_ref()
                            .is_none_or(|current| current.time() <= provisional.time())
                        {
                            forming = Some(provisional);
                        }
                    }
                }
                BarUpdate::Forming(found_series, bar) => {
                    ensure_series(id, series, &found_series)?;
                    if bar.time() > as_of {
                        continue;
                    }
                    earliest = Some(earliest.map_or(bar.time(), |current| current.min(bar.time())));
                    let Some((bucket_start, bucket_end)) = timeframe
                        .bucket_bounds_with_session(bar.time(), &session)
                        .filter(|(start, end)| end - start == duration)
                    else {
                        return Err(AdapterError::new(format!("{id}: bar time overflows")));
                    };
                    if as_of < bucket_end {
                        if bucket_start != bar.time() {
                            return Err(AdapterError::new(format!(
                                "{id}: venue returned an unaligned forming {} bar at {}",
                                timeframe.code(),
                                bar.time()
                            )));
                        }
                        if forming
                            .as_ref()
                            .is_none_or(|current| current.time() <= bar.time())
                        {
                            forming = Some(bar);
                        }
                    }
                }
            }
        }
        if closed.len() >= limit {
            break;
        }
        if added == 0 || !adapter.history_paginates() {
            break;
        }
        let Some(earliest_time) = earliest else {
            break;
        };
        let Some(next_cursor) = earliest_time.checked_sub(1) else {
            break;
        };
        if next_cursor >= cursor {
            break;
        }
        cursor = next_cursor;
    }

    let mut closed_bars: Vec<ClosedBar> = closed.into_values().collect();
    if closed_bars.len() > limit {
        let excess = closed_bars.len() - limit;
        closed_bars.drain(..excess);
    }
    let last_closed_time = closed_bars.last().map(ClosedBar::time);
    let mut updates: Vec<BarUpdate> = closed_bars
        .into_iter()
        .map(|bar| BarUpdate::Closed(series.clone(), bar))
        .collect();
    if let Some(bar) = forming {
        let bucket_end = timeframe
            .bucket_bounds_with_session(bar.time(), &session)
            .map(|(_, end)| end)
            .ok_or_else(|| AdapterError::new(format!("{id}: forming bar time overflows")))?;
        if bar.time() <= as_of
            && as_of < bucket_end
            && last_closed_time.is_none_or(|last| bar.time() > last)
        {
            updates.push(BarUpdate::Forming(series.clone(), bar));
        }
    }
    Ok(updates)
}

fn ensure_series(
    adapter: &str,
    expected: &SeriesKey,
    found: &SeriesKey,
) -> Result<(), AdapterError> {
    if expected == found {
        Ok(())
    } else {
        Err(AdapterError::new(format!(
            "{adapter}: parser returned an update for {} while parsing {}",
            found, expected
        )))
    }
}

/// Default fetch_trade_history implementation shared by every venue adapter.
///
/// Fetches one page of raw trades for a tick series. Newest-first venue payloads are sorted
/// ascending and duplicate trades are removed before at most limit trades at or before
/// end_time are returned. Venues with TradeHistorySupport::Recent reject an end_time cursor;
/// venues with TimeRange accept it and vendors that ignore the cursor are still bounded by
/// the local end-time filter.
pub(crate) fn fetch_trade_history<A: VenueAdapter + ?Sized>(
    adapter: &A,
    client: &HttpClient,
    series: &SeriesKey,
    limit: usize,
    end_time: Option<Time>,
    cancel: &CancelToken,
) -> Result<Vec<Trade>, AdapterError> {
    adapter.validate_series(series)?;
    let id = adapter.descriptor().id();
    let support = adapter.descriptor().trade_history();
    let Some(max_trades) = support.max_trades() else {
        return Err(AdapterError::new(format!(
            "{id}: trade history is not available: {}",
            adapter.descriptor().trade_history_note()
        )));
    };
    if limit == 0 {
        return Err(AdapterError::new(format!(
            "{id}: trade-history limit must be at least 1"
        )));
    }
    if limit > max_trades as usize {
        return Err(AdapterError::new(format!(
            "{id}: requested {limit} trades but this adapter can fetch at most {max_trades} trades per request"
        )));
    }
    if end_time.is_some() && !support.paginates() {
        return Err(AdapterError::new(format!(
            "{id}: trade history does not support paging to older trades"
        )));
    }
    let request = adapter.trade_history_request(series, limit, end_time)?;
    adapter.throttle_history_request(cancel)?;
    if cancel.is_cancelled() {
        return Err(AdapterError::new(format!(
            "{id}: trade-history fetch was cancelled"
        )));
    }
    let response = client.send(&request, cancel).map_err(|error| {
        AdapterError::new(format!("{id}: trade-history request failed: {error}"))
    })?;
    if !(200..=299).contains(&response.status) {
        return Err(AdapterError::new(format!(
            "{id}: trade-history request returned HTTP status {}",
            response.status
        )));
    }
    let trades = adapter.parse_trade_history(series, &response.body)?;
    let mut ordered: Vec<Trade> = ochart_data::sorted_unique_trades(&trades)
        .into_iter()
        .filter(|trade| end_time.is_none_or(|end| trade.time() <= end))
        .collect();
    if ordered.len() > limit {
        let excess = ordered.len() - limit;
        ordered.drain(..excess);
    }
    Ok(ordered)
}
