//! Live venue feeds: history fetch and WebSocket streaming start in parallel on dedicated
//! worker threads per pane, sharing one long-lived keep-alive `HttpClient` and one adapter
//! instance per venue (connection pool and rate-limiter state survive across fetches). Pane
//! changes cancel both workers cooperatively.
//!
//! Live updates travel over the venue WebSocket only - there is no REST polling while a
//! socket is streaming (REST history is fetched for the initial load, older-history paging
//! and reconnect/initial-open gap healing). The WebSocket worker retries transient
//! network/socket failures forever while the pane is active with capped exponential backoff
//! (`backoff_base_ms` -> `backoff_max_ms`), reports `Reconnecting { attempt }` truthfully,
//! resets the attempt count after a successful connection and only reports `Fatal` (Offline)
//! for non-retryable configuration/protocol errors. Every reconnect - and the first open when
//! a bar should already have closed since the history snapshot - spawns a REST gap refetch
//! worker that also retries with capped backoff until it succeeds or the pane feed is
//! cancelled; it never blocks socket reads.
//!
//! Updates are validated in arrival order through `SeriesStore`. One drained frame's worth of
//! updates for a pane is applied as a single batch (`apply_batch`) that returns only the
//! delta (newly closed bars and the final forming bar), so the UI thread never clones the
//! full closed history per update. Every WebSocket message carries the socket worker's receipt
//! instant (`received_at`) so latency probes can split network delay from app processing.
//! Feed states are explicit per pane and the adapter provider is injectable so tests can
//! point adapters at local mock servers.
//!
//! Stream seam for future tick/trade feeds: venue-specific live parsing (including trade-built
//! candles, derived-timeframe aggregation and any stateful trade buffers) stays inside
//! `VenueAdapter::handle_ws_message`, which returns a `Vec<BarUpdate>` per text frame. The
//! socket worker, `apply_batch`, coalescing and the app commit path are stream-agnostic: any
//! adapter that emits closed/forming updates (candles or trade-built tick bars) gets the same
//! validation, once-per-frame batching, in-place chart update, study mirror deltas and receipt
//! timestamps without changing this module.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ochart_adapters::{AdapterRegistry, VenueAdapter};
use ochart_core::{BarUpdate, ClosedBar, FormingBar, SeriesKey, Trade};
use ochart_data::{ApplyOutcome, MergePolicy, RejectReason, SeriesStore, merge_history};
use ochart_net::{CancelToken, HttpClient, NetError, NetErrorKind, WsMessage};

use crate::probe::{WorkHook, WorkKind};
use crate::state::{MAX_PANES, PaneFeedState, VenueInfo};

/// Number of closed bars requested for the first live history batch so the pane paints
/// quickly (time-to-first-candle budget); older bars load on demand when panned left.
///
/// 299 closed bars plus the venue's forming bucket fit one 300-candle OKX page (and inside
/// Coinbase's 350-candle page), so every wave-1 venue paints the uncached first batch from a
/// single REST request instead of two paginated pages.
pub const LIVE_INITIAL_HISTORY_BARS: usize = 299;
/// Number of older closed bars requested per scroll-left pagination page.
pub const LIVE_OLDER_HISTORY_BARS: usize = 500;
/// Maximum trades requested for the initial tick-history snapshot (clamped to each venue's
/// per-request trade cap).
pub const LIVE_INITIAL_TICK_TRADES: usize = 1_000;
/// Maximum trades requested per older tick-history page (clamped to each venue's trade cap).
pub const LIVE_OLDER_TICK_TRADES: usize = 1_000;
/// Extra bars requested on reconnect beyond the count of bars that should have closed.
pub(crate) const GAP_REFETCH_MARGIN_BARS: usize = 3;
/// Cooldown after a failed older-history page fetch before the same pane retries, in
/// milliseconds; doubles per consecutive failure up to [`OLDER_HISTORY_RETRY_MAX_MS`].
pub const OLDER_HISTORY_RETRY_BASE_MS: i64 = 2_000;
/// Maximum cooldown between failed older-history page retries, in milliseconds.
pub const OLDER_HISTORY_RETRY_MAX_MS: i64 = 30_000;
/// Idle read wait for venues that do not use client keepalive text.
const IDLE_READ_WAIT: Duration = Duration::from_secs(3600);

/// Resolves venue adapters for live feeds. The production implementation returns the wave-1
/// keyless adapters; tests inject adapters pointed at local mock servers.
pub trait AdapterProvider: Send + Sync {
    /// Returns an adapter for a venue code (`BINANCE`) or adapter id (`binance`).
    fn adapter(&self, venue: &str) -> Option<Arc<dyn VenueAdapter>>;
}

/// Default provider backed by the seven wave-1 keyless public venue adapters.
#[derive(Clone, Copy, Debug, Default)]
pub struct Wave1AdapterProvider;

impl AdapterProvider for Wave1AdapterProvider {
    fn adapter(&self, venue: &str) -> Option<Arc<dyn VenueAdapter>> {
        ochart_adapters::adapter_for_venue(venue)
    }
}

/// Tunable live-feed timing (injectable for deterministic tests).
///
/// The WebSocket worker retries transient failures indefinitely while the pane is active:
/// attempt `n` waits `min(backoff_base_ms * 2^(n-1), backoff_max_ms)` and the attempt count
/// resets after a successful connection. Reconnect/initial-open gap refetches use the same
/// capped backoff for their own retries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveFeedOptions {
    /// No valid live data for this long (using the app tick clock) marks the feed `STALE`.
    pub stale_after_ms: i64,
    /// Data lag behind the app clock beyond this marks the feed `DELAYED`.
    pub delayed_after_ms: i64,
    /// Base reconnect and gap-refetch retry backoff in milliseconds.
    pub backoff_base_ms: u64,
    /// Maximum reconnect and gap-refetch retry backoff in milliseconds.
    pub backoff_max_ms: u64,
    /// WebSocket connect + handshake timeout in milliseconds.
    pub connect_timeout_ms: u64,
    /// Test/diagnostic override for the keepalive interval of adapters that publish a
    /// keepalive message; `None` uses `LiveSubscription::keepalive_interval_ms`.
    pub keepalive_override_ms: Option<u64>,
}

impl Default for LiveFeedOptions {
    fn default() -> Self {
        Self {
            stale_after_ms: 30_000,
            delayed_after_ms: 5_000,
            backoff_base_ms: 250,
            backoff_max_ms: 5_000,
            connect_timeout_ms: 10_000,
            keepalive_override_ms: None,
        }
    }
}

/// Cumulative live-update coalescing counters for the app instance.
///
/// The app drains every WebSocket message queued since the previous frame and applies one
/// coalesced batch per pane: closed bars are appended in order, the latest forming bar is
/// committed once, auto price scales refresh once and studies are submitted at most once.
/// Tests and diagnostics read these counters to prove that N rapid updates in one frame cause
/// at most one chart commit and one study submission.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiveUpdateStats {
    /// Coalesced live update batches delivered to a pane. Normally one per pane per frame;
    /// an interleaved non-update message for the same pane flushes the pending updates first
    /// to preserve arrival order, so a frame can record more than one batch for a pane.
    pub batches: u64,
    /// Bar updates carried by those batches.
    pub updates: u64,
    /// Closed bars appended to pane history by live batches.
    pub closed_bars: u64,
    /// Forming-bar commits written to the chart (at most one per batch).
    pub forming_commits: u64,
    /// Chart series commits with an auto-scale refresh (at most one per batch).
    pub chart_commits: u64,
    /// Study compute jobs submitted to the study worker.
    pub study_submits: u64,
}

/// Timing record for one WebSocket update message applied by the app.
///
/// Recorded for latency diagnostics and the `live_timing_probe` harness: `received_at` is
/// captured by the socket worker when the venue text frame has been read (before parsing),
/// `applied_at` is captured on the UI thread right after the coalesced batch that contained
/// the message updated the pane model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveLatencySample {
    /// Pane that received the update.
    pub pane: usize,
    /// Instant the socket worker finished reading the WebSocket text frame carrying it.
    pub received_at: Instant,
    /// Instant the UI thread finished applying the coalesced batch containing it.
    pub applied_at: Instant,
    /// Bar updates carried by this WebSocket message.
    pub updates: usize,
    /// Closed bars appended by the containing coalesced batch.
    pub closed_bars: usize,
    /// Latest close price after the containing batch, when any bar is present.
    pub latest_price: Option<f64>,
}

/// Screenshot/metadata catalog entry shown by the venue picker and About dialog.
pub fn venue_catalog() -> Vec<VenueInfo> {
    let registry = AdapterRegistry::wave1();
    registry
        .adapters()
        .iter()
        .map(|adapter| {
            let descriptor = adapter.descriptor();
            let rate_limit = match descriptor.primary_rate_limit() {
                Ok(spec) => {
                    let documented = if spec.is_published() {
                        format!(
                            "{}/{} ms documented, ",
                            spec.documented_requests().unwrap_or(0),
                            spec.documented_window_ms().unwrap_or(0)
                        )
                    } else {
                        String::from("no published budget, ")
                    };
                    format!(
                        "{}: {}client {:.2} req/s burst {:.0}",
                        spec.name(),
                        documented,
                        spec.client_rate_per_second(),
                        spec.client_burst()
                    )
                }
                Err(_) => String::from("rate-limit metadata unavailable"),
            };
            VenueInfo {
                code: descriptor.venue_code().to_owned(),
                display_name: descriptor.display_name().to_owned(),
                attribution: descriptor.attribution_text().to_owned(),
                terms_class: descriptor.terms_class().to_owned(),
                terms_snapshot: descriptor.terms_snapshot_date().to_owned(),
                docs_url: descriptor.docs_url().to_owned(),
                local_use_notice: descriptor.local_use_notice().to_owned(),
                history_note: descriptor.history_note().to_owned(),
                asset_class: descriptor.asset_class(),
                exchange_type: descriptor.exchange_type(),
                rate_limit,
                symbols: adapter
                    .default_symbols()
                    .into_iter()
                    .map(|symbol| symbol.symbol().to_owned())
                    .collect(),
                supports_history: descriptor.supports_history(),
                supports_live: descriptor.supports_live(),
                supports_trades: descriptor.supports_trades(),
                trade_history_note: descriptor.trade_history_note().to_owned(),
            }
        })
        .collect()
}

/// Canonical symbol for a venue from the catalog.
pub fn venue_for<'a>(catalog: &'a [VenueInfo], venue: &str) -> Option<&'a VenueInfo> {
    catalog
        .iter()
        .find(|info| info.code.eq_ignore_ascii_case(venue.trim()))
}

/// Venue codes offered by the picker in menu order.
pub fn venue_codes(catalog: &[VenueInfo]) -> Vec<String> {
    let mut codes = vec![String::from(crate::state::DEMO_VENUE)];
    codes.extend(catalog.iter().map(|info| info.code.clone()));
    codes
}

/// Live feed state message kind delivered from worker threads to the UI thread.
pub enum LiveMessage {
    /// History fetch finished on the history worker.
    History {
        /// Connection identifier; stale ids are ignored.
        conn_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Pane request id the fetch was issued for.
        job_id: u64,
        /// Series that was fetched.
        series: SeriesKey,
        /// Venue code.
        venue: String,
        /// Bar updates (closed history plus optional forming) or an error.
        result: Result<Vec<BarUpdate>, String>,
        /// Worker elapsed milliseconds.
        elapsed_ms: u128,
    },
    /// Socket state transition.
    State {
        /// Connection identifier.
        conn_id: u64,
        /// Target pane slot.
        pane: usize,
        /// New explicit feed state.
        state: PaneFeedState,
    },
    /// Validated bar updates decoded from a WebSocket text message.
    Updates {
        /// Connection identifier.
        conn_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Full identity of the series the socket is subscribed to.
        series: SeriesKey,
        /// Bar updates in venue order.
        updates: Vec<BarUpdate>,
        /// Instant the socket worker finished reading the venue text frame (before parsing),
        /// used to split network delay from app processing in latency probes.
        received_at: Instant,
    },
    /// Malformed or unrecognized WebSocket message (logged, never fatal).
    ProtocolIssue {
        /// Connection identifier.
        conn_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Short error text.
        detail: String,
    },
    /// Non-retryable configuration/protocol failure; the feed is offline until retried.
    Fatal {
        /// Connection identifier.
        conn_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Last error text.
        detail: String,
    },
    /// REST history fetched on the socket worker right after a (re)connect to heal bars that
    /// closed during a disconnect or while the initial history was loading.
    GapHistory {
        /// Connection identifier.
        conn_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Full identity of the series the gap refetch belongs to.
        series: SeriesKey,
        /// Bar updates from `fetch_history` (closed bars history plus a possible forming bar).
        updates: Vec<BarUpdate>,
        /// Fetch failure text when the refetch failed (the live socket continues regardless).
        error: Option<String>,
        /// Worker elapsed milliseconds.
        elapsed_ms: u128,
    },
    /// Older history page fetched for scroll-left pagination.
    OlderHistory {
        /// Connection identifier.
        conn_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Pane request id the pagination was issued for.
        job_id: u64,
        /// Series that was fetched.
        series: SeriesKey,
        /// Oldest closed bar time before this page was requested (cutoff passed to the adapter).
        before_time: i64,
        /// Bar updates returned by `fetch_history`.
        result: Result<Vec<BarUpdate>, String>,
        /// Worker elapsed milliseconds.
        elapsed_ms: u128,
    },
    /// Raw trades decoded from a WebSocket trade subscription (tick timeframes).
    Trades {
        /// Connection identifier; stale ids are ignored.
        conn_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Full identity of the series the socket is subscribed to.
        series: SeriesKey,
        /// Raw trades in venue payload order.
        trades: Vec<Trade>,
        /// Instant the socket worker finished reading the venue text frame.
        received_at: Instant,
    },
    /// Initial trade-history backfill finished on the history worker for a tick pane.
    TickHistory {
        /// Connection identifier.
        conn_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Pane request id the fetch was issued for.
        job_id: u64,
        /// Series that was fetched.
        series: SeriesKey,
        /// Venue code.
        venue: String,
        /// Raw trades (oldest history venues) or an error. Stream-only venues report Ok(empty).
        result: Result<Vec<Trade>, String>,
        /// Worker elapsed milliseconds.
        elapsed_ms: u128,
    },
    /// A tick gap refetch started on the socket worker before State::Live and any trade
    /// frames; live trades arriving for this connection are buffered until the matching
    /// `TickGap` result is merged with them in chronological order.
    TickGapStarted {
        /// Connection identifier.
        conn_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Gap refetch generation (monotonic per socket worker); stale results are ignored.
        gap_id: u64,
    },
    /// Trade-history gap refetch result after a tick socket (re)connect.
    TickGap {
        /// Connection identifier.
        conn_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Full identity of the series the gap refetch belongs to.
        series: SeriesKey,
        /// Gap refetch generation matching the preceding `TickGapStarted`.
        gap_id: u64,
        /// Raw trades fetched at or after the reconnect (overlap is deduplicated).
        trades: Vec<Trade>,
        /// Fetch failure text when the refetch failed (the live socket continues regardless).
        error: Option<String>,
        /// Worker elapsed milliseconds.
        elapsed_ms: u128,
    },
    /// Tick reconnect gap refetch is unavailable because the venue streams trades only.
    TickGapUnavailable {
        /// Connection identifier.
        conn_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Honest description of the trade-feed coverage limitation.
        detail: String,
    },
    /// Older tick trades fetched for scroll-left pagination (time-ranged venues).
    OlderTickTrades {
        /// Connection identifier.
        conn_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Pane request id the pagination was issued for.
        job_id: u64,
        /// Series that was fetched.
        series: SeriesKey,
        /// Oldest closed bar time before this page was requested.
        before_time: i64,
        /// Raw trades returned by `fetch_trade_history` at or before `before_time - 1`.
        result: Result<Vec<Trade>, String>,
        /// Worker elapsed milliseconds.
        elapsed_ms: u128,
    },
}

/// Result of merging REST gap history into a pane's live series on the UI thread.
#[derive(Clone, Debug, PartialEq)]
pub struct GapHeal {
    /// Full normalized closed history after the merge (existing bars kept, missing inserted).
    pub bars: Vec<ClosedBar>,
    /// Current forming bar after the merge.
    pub forming: Option<FormingBar>,
    /// Closed bars newly appended after the previous last closed bar.
    pub newly_closed: Vec<ClosedBar>,
    /// Number of closed bars added by the merge.
    pub added: usize,
    /// Overlapping timestamps whose fetched values differed from stored history (kept existing).
    pub conflicts: usize,
    /// True when the merged series differs from the stored series (nothing to apply when false).
    pub changed: bool,
}

/// Result of merging an older fetched history page before the pane's live series.
#[derive(Clone, Debug, PartialEq)]
pub struct OlderHeal {
    /// Full merged closed history in ascending order.
    pub bars: Vec<ClosedBar>,
    /// Older closed bars added in front of the existing history.
    pub added: usize,
    /// Overlapping timestamps whose fetched values differed (existing bars kept).
    pub conflicts: usize,
}

/// Delta returned by applying one drained frame's worth of live updates to a pane's
/// `SeriesStore` through [`LiveFeedManager::apply_batch`].
///
/// The UI thread appends `closed` to the pane history and chart series in place and commits
/// `forming` once; no full closed-history snapshot is cloned per update.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveBatch {
    /// True when the pane has a live series registered (the batch was validated against it).
    pub has_series: bool,
    /// Newly appended closed bars in ascending order (validated, duplicates excluded).
    pub closed: Vec<ClosedBar>,
    /// Latest forming bar after the whole batch (`None` when finalized or absent).
    pub forming: Option<FormingBar>,
    /// True when at least one forming update was accepted by the store in this batch.
    pub forming_updated: bool,
    /// True when any update in the batch changed the stored series.
    pub changed: bool,
    /// Closed bars evicted from the front by the store's per-series cap.
    pub evicted_closed: usize,
    /// Number of duplicate updates ignored.
    pub duplicates: usize,
    /// Rejected updates with plain-language reasons, in arrival order.
    pub rejected: Vec<String>,
}

impl LiveBatch {
    /// Latest closed-bar open time appended by the batch, when any closed bar arrived.
    pub fn last_closed_time(&self) -> Option<i64> {
        self.closed.last().map(ClosedBar::time)
    }
}

/// Normalized history snapshot returned by `LiveFeedManager::insert_history`.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveHistory {
    /// Normalized closed bars in ascending order.
    pub bars: Vec<ClosedBar>,
    /// Optional forming bar newer than the last closed bar.
    pub forming: Option<FormingBar>,
}

struct PaneSeries {
    series: SeriesKey,
    store: SeriesStore,
}

/// Handshake for the initial-open gap check between the socket worker (which may open its
/// first connection before the REST history result lands) and the UI thread applying that
/// history. `socket_opened` is set once the first connection is open; `claimed` makes the
/// initial check run at most once, from whichever of history insertion or the app clock tick
/// first observes both the open socket and a known last closed bar.
struct InitialGapGate {
    socket_opened: AtomicBool,
    claimed: AtomicBool,
}

impl InitialGapGate {
    fn new() -> Self {
        Self {
            socket_opened: AtomicBool::new(false),
            claimed: AtomicBool::new(false),
        }
    }
}

fn reject_text(reason: &RejectReason) -> String {
    match reason {
        RejectReason::OutOfOrderClosed => String::from("out-of-order closed bar"),
        RejectReason::ClosedConflict => String::from("conflicting closed bar"),
        RejectReason::OutOfOrderForming => String::from("out-of-order forming bar"),
        RejectReason::FormingNotAfterClosed => {
            String::from("forming bar not newer than closed history")
        }
    }
}

/// Owns live-feed worker threads, cancellation tokens and per-pane normalized series.
pub struct LiveFeedManager {
    sender: Sender<LiveMessage>,
    receiver: Receiver<LiveMessage>,
    provider: Arc<dyn AdapterProvider>,
    hook: Arc<dyn WorkHook>,
    options: LiveFeedOptions,
    conn_seq: u64,
    pending_history: usize,
    active_conns: [Option<u64>; MAX_PANES],
    cancels: [Option<CancelToken>; MAX_PANES],
    stores: [Option<PaneSeries>; MAX_PANES],
    /// Last closed bar open time per pane, shared with the socket worker for gap sizing.
    last_closed: [Arc<AtomicI64>; MAX_PANES],
    /// Per-pane initial-open gap check handshake shared with the socket worker.
    initial_gaps: [Arc<InitialGapGate>; MAX_PANES],
    /// Latest app tick timestamp, shared with socket workers to size reconnect gap refetches.
    clock_ms: Arc<AtomicI64>,
    /// In-flight older-history pagination request id per pane.
    older_pending: [Option<u64>; MAX_PANES],
    /// Long-lived keep-alive HTTP client shared by every history, older-page and gap worker of
    /// this manager so TLS sessions and pooled connections are reused across fetches.
    client: Arc<HttpClient>,
    /// Adapter instances resolved from the provider, cached per venue code so each venue keeps
    /// one connection configuration and one rate-limiter bucket across fetches.
    adapters: HashMap<String, Arc<dyn VenueAdapter>>,
    /// Gap-refetch workers spawned from socket worker threads (joined at shutdown).
    extra_threads: Arc<Mutex<Vec<JoinHandle<()>>>>,
    /// Cumulative count of bar updates queued by socket workers (test/diagnostic hook to
    /// wait until a burst is queued before pumping a single frame).
    queued_updates: Arc<AtomicU64>,
    threads: Vec<JoinHandle<()>>,
}

impl LiveFeedManager {
    /// Creates the manager and its internal message channel (no threads spawned yet).
    pub fn new(
        provider: Arc<dyn AdapterProvider>,
        hook: Arc<dyn WorkHook>,
        options: LiveFeedOptions,
    ) -> Self {
        let (sender, receiver) = mpsc::channel::<LiveMessage>();
        Self {
            sender,
            receiver,
            provider,
            hook,
            options,
            conn_seq: 1,
            pending_history: 0,
            active_conns: [None; MAX_PANES],
            cancels: std::array::from_fn(|_| None),
            stores: std::array::from_fn(|_| None),
            last_closed: std::array::from_fn(|_| Arc::new(AtomicI64::new(i64::MIN))),
            initial_gaps: std::array::from_fn(|_| Arc::new(InitialGapGate::new())),
            clock_ms: Arc::new(AtomicI64::new(0)),
            older_pending: [None; MAX_PANES],
            client: Arc::new(HttpClient::new()),
            adapters: HashMap::new(),
            extra_threads: Arc::new(Mutex::new(Vec::new())),
            queued_updates: Arc::new(AtomicU64::new(0)),
            threads: Vec::new(),
        }
    }

    /// Returns (and caches) the adapter for `venue`, reusing one instance per venue code.
    ///
    /// Sharing the adapter keeps its rate limiter state and endpoint configuration across the
    /// initial history fetch, older-history pages, gap refetches and the WebSocket worker. The
    /// production provider creates a fresh keyless adapter per call, so caching is what makes
    /// those workers share one instance.
    pub fn adapter_for(&mut self, venue: &str) -> Option<Arc<dyn VenueAdapter>> {
        let key = venue.trim().to_ascii_uppercase();
        if let Some(adapter) = self.adapters.get(&key) {
            return Some(Arc::clone(adapter));
        }
        let adapter = self.provider.adapter(venue)?;
        self.adapters.insert(key, Arc::clone(&adapter));
        Some(adapter)
    }

    /// Publishes the app tick clock used to size reconnect and initial-open gap refetches,
    /// and retries any initial-open gap check that was waiting for the clock to be known.
    pub fn set_clock_ms(&mut self, now_ms: i64) {
        self.clock_ms.store(now_ms, Ordering::SeqCst);
        self.retry_initial_gap_refetches();
    }

    /// Runs the initial-open gap check for every pane that is waiting on it. Called after the
    /// clock is published so a history result applied before the first tick still heals.
    fn retry_initial_gap_refetches(&mut self) {
        for pane in 0..MAX_PANES {
            self.try_initial_gap_refetch(pane);
        }
    }

    /// Evaluates the initial-open gap refetch once the socket worker opened its first
    /// connection and both the REST history (`last_closed`) and the app clock are known.
    ///
    /// With parallel socket start the socket normally connects before `insert_history` sets
    /// `last_closed`, so the connect-time check saw no history and skipped the heal, missing
    /// bars that closed between the REST snapshot and the socket subscription. The gate runs
    /// the check exactly once from whichever of `insert_history` or `set_clock_ms` first sees
    /// all three conditions; reconnects keep running their own gap refetch on every open.
    fn try_initial_gap_refetch(&mut self, pane: usize) {
        let Some(gate) = self.initial_gaps.get(pane).map(Arc::clone) else {
            return;
        };
        if gate.claimed.load(Ordering::SeqCst)
            || !gate.socket_opened.load(Ordering::SeqCst)
            || self.clock_ms.load(Ordering::SeqCst) <= 0
            || self.last_closed[pane].load(Ordering::SeqCst) == i64::MIN
        {
            return;
        }
        let Some(conn_id) = self.active_conns[pane] else {
            return;
        };
        let Some(series) = self
            .stores
            .get(pane)
            .and_then(|slot| slot.as_ref())
            .map(|entry| entry.series.clone())
        else {
            return;
        };
        let Some(token) = self.cancels.get(pane).and_then(|slot| slot.clone()) else {
            return;
        };
        if gate.claimed.swap(true, Ordering::SeqCst) {
            return;
        }
        if crate::trade_bars::uses_trade_feed(series.timeframe()) {
            // Tick panes run their overlap refetch on the socket worker at every (re)connect
            // so the TickGapStarted barrier is ordered before any trade frames; the manager
            // initial-open gate is only for candle bar-time gaps.
            return;
        }
        let Some(adapter) = self.adapter_for(series.venue()) else {
            return;
        };
        let Some(limit) = gap_refetch_limit(
            adapter.as_ref(),
            &series,
            false,
            &self.last_closed[pane],
            &self.clock_ms,
        ) else {
            return;
        };
        spawn_gap_refetch(GapRefetchWorker {
            sender: self.sender.clone(),
            adapter,
            series,
            pane,
            conn_id,
            token,
            client: Arc::clone(&self.client),
            hook: Arc::clone(&self.hook),
            extra_threads: Arc::clone(&self.extra_threads),
            retry_base_ms: self.options.backoff_base_ms,
            retry_max_ms: self.options.backoff_max_ms,
            limit,
            trade_bars: false,
            gap_id: 0,
        });
    }

    /// Last closed bar open time known for `pane` (shared with the socket worker).
    pub fn last_closed_time(&self, pane: usize) -> Option<i64> {
        let value = self.last_closed.get(pane)?.load(Ordering::Relaxed);
        (value != i64::MIN).then_some(value)
    }

    fn set_last_closed(&self, pane: usize, time: Option<i64>) {
        if let Some(slot) = self.last_closed.get(pane) {
            slot.store(time.unwrap_or(i64::MIN), Ordering::Relaxed);
        }
    }

    /// Adapter provider used for validation and feed threads.
    pub fn provider(&self) -> &Arc<dyn AdapterProvider> {
        &self.provider
    }

    /// Live-feed timing options.
    pub fn options(&self) -> &LiveFeedOptions {
        &self.options
    }

    /// Number of history fetches still awaiting a result (including cancelled ones).
    pub fn pending_jobs(&self) -> usize {
        self.pending_history
    }

    /// Cumulative number of bar updates queued by WebSocket workers since the manager was
    /// created. Tests snapshot it before a burst and wait for the expected delta so the whole
    /// burst is queued before a single `App::frame` pump.
    pub fn queued_updates(&self) -> u64 {
        self.queued_updates.load(Ordering::SeqCst)
    }

    /// Active connection id for `pane`, when a live feed was requested.
    pub fn active_conn(&self, pane: usize) -> Option<u64> {
        self.active_conns.get(pane).copied().flatten()
    }

    /// Cancels any history/WebSocket workers for `pane` and clears its live series.
    pub fn cancel_pane(&mut self, pane: usize) {
        if let Some(slot) = self.cancels.get_mut(pane)
            && let Some(token) = slot.take()
        {
            token.cancel();
        }
        if let Some(slot) = self.active_conns.get_mut(pane) {
            *slot = None;
        }
        if let Some(slot) = self.stores.get_mut(pane) {
            *slot = None;
        }
        self.set_last_closed(pane, None);
        if let Some(slot) = self.older_pending.get_mut(pane) {
            *slot = None;
        }
        self.prune_threads();
    }

    /// Cancels every feed and clears all live series.
    pub fn cancel_all(&mut self) {
        for pane in 0..MAX_PANES {
            self.cancel_pane(pane);
        }
    }

    fn prune_threads(&mut self) {
        self.threads.retain(|handle| !handle.is_finished());
        if let Ok(mut extras) = self.extra_threads.lock() {
            extras.retain(|handle| !handle.is_finished());
        }
    }

    /// Starts the first history fetch and the WebSocket stream for `pane` in parallel on
    /// named worker threads. Cancels any previous feed for the pane first. Returns the new
    /// connection id or a plain-language error.
    ///
    /// Both workers share the manager's keep-alive [`HttpClient`] and cached venue adapter, and
    /// both use the pane's cancellation token: changing the pane source cancels the history
    /// fetch and closes the socket together. Early socket messages that arrive before the
    /// history result are buffered by the app until its series store is ready.
    pub fn request_history(
        &mut self,
        pane: usize,
        job_id: u64,
        series: SeriesKey,
        venue: &str,
        requested_bars: usize,
    ) -> Result<u64, String> {
        if pane >= MAX_PANES {
            return Err(String::from("pane index out of range"));
        }
        self.cancel_pane(pane);
        let adapter = self
            .adapter_for(venue)
            .ok_or_else(|| format!("Venue {venue} adapter is not available."))?;
        let trade_bars = crate::trade_bars::uses_trade_feed(series.timeframe());
        let (limit, tick_history, tick_limit) = if trade_bars {
            adapter
                .validate_series(&series)
                .map_err(|error| error.message().to_owned())?;
            let support = adapter.descriptor().trade_history();
            if !support.is_supported() {
                return Err(format!(
                    "{venue} {} does not publish a trade feed for tick bars: {}",
                    series.symbol(),
                    adapter.descriptor().trade_history_note()
                ));
            }
            let tick_limit = tick_history_limit(adapter.as_ref(), LIVE_INITIAL_TICK_TRADES);
            (tick_limit.max(1), support.supports_history(), tick_limit)
        } else {
            let cap = adapter.max_history_bars(series.timeframe()).max(1);
            (requested_bars.min(cap).max(1), false, 0)
        };
        let conn_id = self.conn_seq;
        self.conn_seq = self.conn_seq.wrapping_add(1).max(1);
        let token = CancelToken::new();
        self.cancels[pane] = Some(token.clone());
        self.active_conns[pane] = Some(conn_id);
        self.stores[pane] = None;
        self.set_last_closed(pane, None);
        self.older_pending[pane] = None;
        let initial_gap = Arc::new(InitialGapGate::new());
        self.initial_gaps[pane] = Arc::clone(&initial_gap);
        let sender = self.sender.clone();
        let hook = Arc::clone(&self.hook);
        let client = Arc::clone(&self.client);
        let venue_owned = venue.to_owned();
        let worker_series = series.clone();
        let history_adapter = Arc::clone(&adapter);
        let history_token = token.clone();
        if trade_bars && !tick_history {
            // Stream-only trade feed: there is no REST history to fetch, so seed an empty
            // tick snapshot immediately and let live trades build bars from zero.
            let _ = self.sender.send(LiveMessage::TickHistory {
                conn_id,
                pane,
                job_id,
                series: series.clone(),
                venue: venue.to_owned(),
                result: Ok(Vec::new()),
                elapsed_ms: 0,
            });
            self.pending_history += 1;
        } else {
            let handle = thread::Builder::new()
                .name(format!("ochart-live-hist-{pane}"))
                .spawn(move || {
                    hook.on_work(WorkKind::LiveHistory);
                    let started = Instant::now();
                    if trade_bars {
                        let result = history_adapter
                            .fetch_trade_history(
                                &client,
                                &worker_series,
                                tick_limit,
                                None,
                                &history_token,
                            )
                            .map_err(|error| error.message().to_owned());
                        let _ = sender.send(LiveMessage::TickHistory {
                            conn_id,
                            pane,
                            job_id,
                            series: worker_series,
                            venue: venue_owned,
                            result,
                            elapsed_ms: started.elapsed().as_millis(),
                        });
                    } else {
                        let result = history_adapter
                            .fetch_history(&client, &worker_series, limit, None, &history_token)
                            .map_err(|error| error.message().to_owned());
                        let _ = sender.send(LiveMessage::History {
                            conn_id,
                            pane,
                            job_id,
                            series: worker_series,
                            venue: venue_owned,
                            result,
                            elapsed_ms: started.elapsed().as_millis(),
                        });
                    }
                })
                .map_err(|error| format!("failed to spawn live history worker: {error}"))?;
            self.threads.push(handle);
            self.pending_history += 1;
        }
        // Start the live socket immediately, in parallel with the REST history fetch. The
        // subscription is pure request configuration; a failure is reported as an explicit
        // per-pane error state once the history result is applied.
        let subscription = if trade_bars {
            adapter.trade_subscription(&series)
        } else {
            adapter.live_subscription(&series)
        };
        match subscription {
            Ok(subscription) => {
                let worker = SocketWorker {
                    sender: self.sender.clone(),
                    adapter,
                    subscription,
                    series,
                    pane,
                    conn_id,
                    options: self.options,
                    token,
                    last_closed: Arc::clone(&self.last_closed[pane]),
                    initial_gap,
                    clock_ms: Arc::clone(&self.clock_ms),
                    client: Arc::clone(&self.client),
                    hook: Arc::clone(&self.hook),
                    extra_threads: Arc::clone(&self.extra_threads),
                    queued_updates: Arc::clone(&self.queued_updates),
                    trade_bars,
                };
                match thread::Builder::new()
                    .name(format!("ochart-live-ws-{pane}"))
                    .spawn(move || live_socket_loop(worker))
                {
                    Ok(handle) => self.threads.push(handle),
                    Err(error) => {
                        let _ = self.sender.send(LiveMessage::State {
                            conn_id,
                            pane,
                            state: PaneFeedState::Error(format!(
                                "failed to spawn live socket worker: {error}"
                            )),
                        });
                    }
                }
            }
            Err(error) => {
                let _ = self.sender.send(LiveMessage::State {
                    conn_id,
                    pane,
                    state: PaneFeedState::Error(error.message().to_owned()),
                });
            }
        }
        Ok(conn_id)
    }

    /// Normalizes fetched history through a fresh `SeriesStore` for `pane`.
    pub fn insert_history(
        &mut self,
        pane: usize,
        series: SeriesKey,
        updates: Vec<BarUpdate>,
    ) -> Result<LiveHistory, String> {
        if pane >= MAX_PANES {
            return Err(String::from("pane index out of range"));
        }
        let mut closed: Vec<ClosedBar> = Vec::new();
        let mut forming: Option<FormingBar> = None;
        for update in updates {
            if update.series() != &series {
                continue;
            }
            match update {
                BarUpdate::Closed(_, bar) => closed.push(bar),
                BarUpdate::Forming(_, bar) => {
                    if forming
                        .as_ref()
                        .is_none_or(|current| current.time() <= bar.time())
                    {
                        forming = Some(bar);
                    }
                }
            }
        }
        if closed.is_empty() && forming.is_none() {
            return Err(String::from("venue returned no bars for this series"));
        }
        let mut store = SeriesStore::new();
        let outcome = store.insert_history(series.clone(), closed);
        if let Some(bar) = forming {
            let _ = store.apply_update(&BarUpdate::Forming(series.clone(), bar));
        }
        let snapshot = store
            .snapshot(&series)
            .ok_or_else(|| String::from("venue returned no bars for this series"))?;
        let last = snapshot.bars.last().map(ClosedBar::time);
        let history = LiveHistory {
            bars: snapshot.bars,
            forming: snapshot.forming,
        };
        let _ = outcome;
        self.stores[pane] = Some(PaneSeries { series, store });
        self.set_last_closed(pane, last);
        // If the socket already connected while this history was in flight, the initial-open
        // gap check can now run with a known last closed bar.
        self.try_initial_gap_refetch(pane);
        Ok(history)
    }

    /// Registers a tick pane's history snapshot (closed tick bars plus optional forming bar)
    /// in its `SeriesStore`. An empty snapshot is accepted for venues whose trade feed is
    /// live-stream only; live trades then seed the store through `apply_batch`.
    pub fn insert_tick_history(
        &mut self,
        pane: usize,
        series: SeriesKey,
        closed: Vec<ClosedBar>,
        forming: Option<FormingBar>,
    ) -> Result<LiveHistory, String> {
        if pane >= MAX_PANES {
            return Err(String::from("pane index out of range"));
        }
        let mut store = SeriesStore::new();
        let _ = store.insert_history(series.clone(), closed);
        if let Some(bar) = forming {
            let _ = store.apply_update(&BarUpdate::Forming(series.clone(), bar));
        }
        let history = match store.snapshot(&series) {
            Some(snapshot) => LiveHistory {
                bars: snapshot.bars,
                forming: snapshot.forming,
            },
            None => LiveHistory {
                bars: Vec::new(),
                forming: None,
            },
        };
        // Tick panes mark the initial-open handshake as ready even with zero closed bars so
        // the socket-open gap overlap check can run once the history snapshot is applied.
        let last = history
            .bars
            .last()
            .map(ClosedBar::time)
            .or_else(|| history.forming.map(|bar| bar.time()))
            .or(Some(0));
        self.stores[pane] = Some(PaneSeries { series, store });
        self.set_last_closed(pane, last);
        self.try_initial_gap_refetch(pane);
        Ok(history)
    }

    /// Applies one drained frame's worth of live updates for `pane` in arrival order through
    /// the pane's `SeriesStore` (validating ordering, duplicates and forming/closed
    /// replacement in the data layer) and returns only the delta the UI thread needs.
    ///
    /// Unlike a snapshot per update this never clones the closed history: closed bars the
    /// store appended are copied out individually (usually one bar), forming updates are O(1)
    /// in the history length and the final forming bar is read back once. Duplicates and
    /// rejections are reported without changing the series. Callers append
    /// [`LiveBatch::closed`] to the pane history and chart series in place and commit
    /// [`LiveBatch::forming`] once.
    pub fn apply_batch(&mut self, pane: usize, updates: &[BarUpdate]) -> LiveBatch {
        let mut batch = LiveBatch::default();
        let Some(entry) = self.stores.get_mut(pane).and_then(|slot| slot.as_mut()) else {
            return batch;
        };
        batch.has_series = true;
        let series = entry.series.clone();
        let mut last_closed: Option<i64> = None;
        for update in updates {
            if update.series() != &series {
                batch
                    .rejected
                    .push(String::from("update belongs to another series"));
                continue;
            }
            match update {
                BarUpdate::Forming(_, _) => match entry.store.apply_update(update) {
                    ApplyOutcome::Applied(_) => {
                        batch.changed = true;
                        batch.forming_updated = true;
                    }
                    ApplyOutcome::Duplicate => batch.duplicates += 1,
                    ApplyOutcome::Rejected(reason) => batch.rejected.push(reject_text(&reason)),
                },
                BarUpdate::Closed(_, bar) => match entry.store.apply_update(update) {
                    ApplyOutcome::Applied(applied) => {
                        batch.changed = true;
                        batch.closed.push(*bar);
                        batch.evicted_closed =
                            batch.evicted_closed.saturating_add(applied.evicted_closed);
                        last_closed = Some(bar.time());
                    }
                    ApplyOutcome::Duplicate => batch.duplicates += 1,
                    ApplyOutcome::Rejected(reason) => batch.rejected.push(reject_text(&reason)),
                },
            }
        }
        if batch.changed {
            batch.forming = entry.store.forming(&series);
        }
        if let Some(last) = last_closed {
            self.set_last_closed(pane, Some(last));
        }
        batch
    }

    /// Rebuilds the pane's `SeriesStore` from the pane's current closed history and forming bar
    /// (used after replay applied buffered live updates).
    pub fn resync_series(
        &mut self,
        pane: usize,
        series: SeriesKey,
        bars: &[ClosedBar],
        forming: Option<FormingBar>,
    ) {
        if pane >= MAX_PANES {
            return;
        }
        let mut store = SeriesStore::new();
        store.insert_history(series.clone(), bars.to_vec());
        if let Some(bar) = forming {
            let _ = store.apply_update(&BarUpdate::Forming(series.clone(), bar));
        }
        let last = store
            .snapshot(&series)
            .and_then(|snapshot| snapshot.last_closed().map(|bar| bar.time()));
        self.stores[pane] = Some(PaneSeries { series, store });
        self.set_last_closed(pane, last);
    }

    /// Merges REST history fetched after a reconnect (or initial-open gap) into the pane's
    /// live series without rewriting existing closed bars.
    ///
    /// Uses `ochart_data::merge_history` with [`MergePolicy::KeepExisting`]: bars already in
    /// the series are never replaced (conflicts are reported), missing bars closed during the
    /// disconnect are inserted in timestamp order through a fresh [`SeriesStore`], and the
    /// newest forming bar (existing or fetched) is re-established when it is newer than the
    /// last closed bar.
    pub fn apply_gap_history(&mut self, pane: usize, updates: Vec<BarUpdate>) -> GapHeal {
        let none = GapHeal {
            bars: Vec::new(),
            forming: None,
            newly_closed: Vec::new(),
            added: 0,
            conflicts: 0,
            changed: false,
        };
        let Some(entry) = self.stores.get_mut(pane).and_then(|slot| slot.as_mut()) else {
            return none;
        };
        let series = entry.series.clone();
        let mut fetched_closed: Vec<ClosedBar> = Vec::new();
        let mut fetched_forming: Option<FormingBar> = None;
        for update in updates {
            if update.series() != &series {
                continue;
            }
            match update {
                BarUpdate::Closed(_, bar) => fetched_closed.push(bar),
                BarUpdate::Forming(_, bar) => {
                    if fetched_forming
                        .as_ref()
                        .is_none_or(|current| current.time() <= bar.time())
                    {
                        fetched_forming = Some(bar);
                    }
                }
            }
        }
        let Some(existing) = entry.store.snapshot(&series) else {
            return none;
        };
        let old_last = existing.last_closed().map(|bar| bar.time());
        let merged = merge_history(&existing.bars, &fetched_closed, MergePolicy::KeepExisting);
        let forming = match (existing.forming, fetched_forming) {
            (Some(old), Some(fetched)) => {
                // On equal open times keep the existing forming bar: it may already carry a
                // newer live WebSocket tick than the REST snapshot.
                if fetched.time() > old.time() {
                    Some(fetched)
                } else {
                    Some(old)
                }
            }
            (None, fetched) => fetched,
            (old, None) => old,
        };
        let mut store = SeriesStore::new();
        store.insert_history(series.clone(), merged.bars.clone());
        if let Some(bar) = forming {
            let _ = store.apply_update(&BarUpdate::Forming(series.clone(), bar));
        }
        // The store validates the forming bar against the merged history; use its result so a
        // forming bar at or before the newest closed bar is never published to the chart.
        let stored_forming = store.forming(&series);
        let changed = merged.bars != existing.bars || stored_forming != existing.forming;
        let newly_closed: Vec<ClosedBar> = merged
            .bars
            .iter()
            .filter(|bar| old_last.is_none_or(|last| bar.time() > last))
            .copied()
            .collect();
        let last = merged.bars.last().map(ClosedBar::time);
        entry.store = store;
        self.set_last_closed(pane, last);
        GapHeal {
            bars: merged.bars,
            forming: stored_forming,
            newly_closed,
            added: merged.added,
            conflicts: merged.conflicts.len(),
            changed,
        }
    }

    /// Merges an older fetched page in front of the pane's live series, keeping existing bars
    /// and the current forming bar unchanged. Returns the merged history for the caller's chart
    /// rebuild; closed history is never rewritten (`MergePolicy::KeepExisting`).
    pub fn apply_older_history(
        &mut self,
        pane: usize,
        fetched_closed: Vec<ClosedBar>,
    ) -> Result<OlderHeal, String> {
        let Some(entry) = self.stores.get_mut(pane).and_then(|slot| slot.as_mut()) else {
            return Err(String::from("live series is not available"));
        };
        let series = entry.series.clone();
        let Some(snapshot) = entry.store.snapshot(&series) else {
            return Err(String::from("live series is not available"));
        };
        let merged = merge_history(&snapshot.bars, &fetched_closed, MergePolicy::KeepExisting);
        if merged.added == 0 {
            return Ok(OlderHeal {
                bars: snapshot.bars,
                added: 0,
                conflicts: merged.conflicts.len(),
            });
        }
        let mut store = SeriesStore::new();
        store.insert_history(series.clone(), merged.bars.clone());
        if let Some(bar) = snapshot.forming {
            let _ = store.apply_update(&BarUpdate::Forming(series, bar));
        }
        let last = merged.bars.last().map(ClosedBar::time);
        entry.store = store;
        self.set_last_closed(pane, last);
        Ok(OlderHeal {
            bars: merged.bars,
            added: merged.added,
            conflicts: merged.conflicts.len(),
        })
    }

    /// Starts an older-history pagination fetch for `pane` on a named worker thread.
    ///
    /// `before_time` is the oldest closed bar currently held; it is passed as the adapter's
    /// as-of cutoff so the venue returns bars strictly older than it. At most one pagination
    /// fetch per pane runs at a time; cancelling the feed cancels it through the pane token.
    pub fn request_older_history(
        &mut self,
        pane: usize,
        job_id: u64,
        series: &SeriesKey,
        venue: &str,
        before_time: i64,
        limit: usize,
    ) -> Result<(), String> {
        if pane >= MAX_PANES {
            return Err(String::from("pane index out of range"));
        }
        let Some(conn_id) = self.active_conns[pane] else {
            return Err(String::from("live feed is not active"));
        };
        if self.older_pending[pane].is_some() {
            return Err(String::from("older history fetch already in flight"));
        }
        let Some(token) = self.cancels[pane].clone() else {
            return Err(String::from("live feed was cancelled"));
        };
        let adapter = self
            .adapter_for(venue)
            .ok_or_else(|| format!("Venue {venue} adapter is not available."))?;
        let trade_bars = crate::trade_bars::uses_trade_feed(series.timeframe());
        let limit = if trade_bars {
            let support = adapter.descriptor().trade_history();
            if !support.paginates() {
                return Err(format!(
                    "older tick history is unavailable for {venue}: {}",
                    adapter.descriptor().trade_history_note()
                ));
            }
            let max = support.max_trades().unwrap_or(1).max(1) as usize;
            limit.clamp(1, max.clamp(1, LIVE_OLDER_TICK_TRADES))
        } else {
            let cap = adapter.max_history_bars(series.timeframe()).max(1);
            limit.clamp(1, cap)
        };
        self.older_pending[pane] = Some(job_id);
        let sender = self.sender.clone();
        let hook = Arc::clone(&self.hook);
        let client = Arc::clone(&self.client);
        let worker_series = series.clone();
        let handle = thread::Builder::new()
            .name(format!("ochart-live-older-{pane}"))
            .spawn(move || {
                hook.on_work(WorkKind::LiveHistory);
                let started = Instant::now();
                if trade_bars {
                    let result = match before_time.checked_sub(1) {
                        Some(end_time) => adapter
                            .fetch_trade_history(
                                &client,
                                &worker_series,
                                limit,
                                Some(end_time),
                                &token,
                            )
                            .map_err(|error| error.message().to_owned()),
                        None => Ok(Vec::new()),
                    };
                    let _ = sender.send(LiveMessage::OlderTickTrades {
                        conn_id,
                        pane,
                        job_id,
                        series: worker_series,
                        before_time,
                        result,
                        elapsed_ms: started.elapsed().as_millis(),
                    });
                } else {
                    let result = adapter
                        .fetch_history(&client, &worker_series, limit, Some(before_time), &token)
                        .map_err(|error| error.message().to_owned());
                    let _ = sender.send(LiveMessage::OlderHistory {
                        conn_id,
                        pane,
                        job_id,
                        series: worker_series,
                        before_time,
                        result,
                        elapsed_ms: started.elapsed().as_millis(),
                    });
                }
            })
            .map_err(|error| format!("failed to spawn older-history worker: {error}"))?;
        self.threads.push(handle);
        Ok(())
    }

    /// True while an older-history pagination fetch is in flight for `pane`.
    pub fn older_pending(&self, pane: usize) -> bool {
        self.older_pending.get(pane).copied().flatten().is_some()
    }

    /// Drains finished live-feed messages without blocking.
    pub fn poll(&mut self) -> Vec<LiveMessage> {
        let messages: Vec<LiveMessage> = self.receiver.try_iter().collect();
        for message in &messages {
            match message {
                LiveMessage::History { .. } | LiveMessage::TickHistory { .. } => {
                    self.pending_history = self.pending_history.saturating_sub(1);
                }
                LiveMessage::OlderHistory {
                    pane,
                    job_id,
                    before_time,
                    ..
                } => {
                    let _ = before_time;
                    if let Some(slot) = self.older_pending.get_mut(*pane)
                        && *slot == Some(*job_id)
                    {
                        *slot = None;
                    }
                }
                LiveMessage::OlderTickTrades { pane, job_id, .. } => {
                    if let Some(slot) = self.older_pending.get_mut(*pane)
                        && *slot == Some(*job_id)
                    {
                        *slot = None;
                    }
                }
                _ => {}
            }
        }
        self.prune_threads();
        messages
    }

    /// Cancels all feeds and joins worker threads (used at app shutdown).
    pub fn shutdown_and_join(&mut self) {
        self.cancel_all();
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
        let extras: Vec<JoinHandle<()>> = self
            .extra_threads
            .lock()
            .map(|mut handles| handles.drain(..).collect())
            .unwrap_or_default();
        for handle in extras {
            let _ = handle.join();
        }
    }
}

impl Drop for LiveFeedManager {
    fn drop(&mut self) {
        self.cancel_all();
        let _ = self.threads.drain(..);
        if let Ok(mut extras) = self.extra_threads.lock() {
            extras.clear();
        }
    }
}

fn truncate_detail(text: &str) -> String {
    let mut out: String = text.chars().filter(|c| !c.is_control()).take(180).collect();
    if text.chars().count() > 180 {
        out.push('…');
    }
    out
}

/// True for connect errors that retrying cannot fix (unusable endpoint configuration or an
/// unsupported scheme). Transient network, DNS, TCP, TLS, timeout, handshake and closed-socket
/// failures are always retryable while the pane feed is active.
fn is_fatal_connect_error(error: &NetError) -> bool {
    matches!(
        error.kind(),
        NetErrorKind::InvalidUrl | NetErrorKind::InvalidRequest | NetErrorKind::Unsupported
    )
}

/// Capped exponential backoff delay for 1-based attempt `attempt`.
fn backoff_delay_ms(attempt: u32, base_ms: u64, max_ms: u64) -> u64 {
    let exponent = attempt.saturating_sub(1).min(20);
    base_ms
        .saturating_mul(1u64 << exponent)
        .min(max_ms.max(base_ms))
}

/// Sleeps up to `delay_ms` in small steps so cancellation is noticed promptly. Returns false
/// when the token was cancelled during the wait.
fn sleep_cancellable(token: &CancelToken, delay_ms: u64) -> bool {
    let mut slept = 0u64;
    while slept < delay_ms {
        if token.is_cancelled() {
            return false;
        }
        let step = 20u64.min(delay_ms - slept);
        thread::sleep(Duration::from_millis(step));
        slept += step;
    }
    !token.is_cancelled()
}

struct SocketWorker {
    sender: Sender<LiveMessage>,
    adapter: Arc<dyn VenueAdapter>,
    subscription: ochart_adapters::LiveSubscription,
    series: SeriesKey,
    pane: usize,
    conn_id: u64,
    options: LiveFeedOptions,
    token: CancelToken,
    last_closed: Arc<AtomicI64>,
    initial_gap: Arc<InitialGapGate>,
    clock_ms: Arc<AtomicI64>,
    client: Arc<HttpClient>,
    hook: Arc<dyn WorkHook>,
    extra_threads: Arc<Mutex<Vec<JoinHandle<()>>>>,
    queued_updates: Arc<AtomicU64>,
    /// True when the socket reads raw trades (second/tick/range timeframes) instead of candles.
    trade_bars: bool,
}

struct GapRefetchWorker {
    sender: Sender<LiveMessage>,
    adapter: Arc<dyn VenueAdapter>,
    series: SeriesKey,
    pane: usize,
    conn_id: u64,
    token: CancelToken,
    client: Arc<HttpClient>,
    hook: Arc<dyn WorkHook>,
    extra_threads: Arc<Mutex<Vec<JoinHandle<()>>>>,
    retry_base_ms: u64,
    retry_max_ms: u64,
    limit: usize,
    /// True for trade-derived panes: fetch raw trades and report `TickGap` instead of `GapHistory`.
    trade_bars: bool,
    /// Gap refetch generation for tick panes (0 for candle gap refetches).
    gap_id: u64,
}

/// Per-request trade limit for a tick-pane history or gap fetch, clamped to the venue cap.
fn tick_history_limit(adapter: &dyn VenueAdapter, wanted: usize) -> usize {
    adapter
        .descriptor()
        .trade_history()
        .max_trades()
        .map(|max| (max as usize).min(wanted).max(1))
        .unwrap_or(0)
}

fn live_socket_loop(worker: SocketWorker) {
    let SocketWorker {
        sender,
        adapter,
        subscription,
        series,
        pane,
        conn_id,
        options,
        token,
        last_closed,
        initial_gap,
        clock_ms,
        client,
        hook,
        extra_threads,
        queued_updates,
        trade_bars,
    } = worker;
    let mut failures: u32 = 0;
    let mut ever_connected = false;
    let mut gap_seq: u64 = 0;
    // Venue keepalive text (for example Bybit {"op":"ping"}) sent at the subscription interval
    // whenever the socket has been idle. The interval can be overridden in tests.
    let keepalive_interval = options
        .keepalive_override_ms
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis)
        .or_else(|| {
            subscription
                .keepalive_interval_ms
                .filter(|ms| *ms > 0)
                .map(Duration::from_millis)
        });
    let keepalive: Option<(&'static str, Duration)> =
        adapter.keepalive_message().zip(keepalive_interval);
    loop {
        if token.is_cancelled() {
            return;
        }
        // The first attempt reports Connecting; every retry already reported its
        // Reconnecting { attempt } state right when the previous attempt failed, so the UI
        // shows RECONNECTING during the backoff wait instead of the stale previous state.
        if failures == 0
            && sender
                .send(LiveMessage::State {
                    conn_id,
                    pane,
                    state: PaneFeedState::Connecting,
                })
                .is_err()
        {
            return;
        }
        match subscription.open(options.connect_timeout_ms, &token) {
            Ok(mut socket) => {
                failures = 0;
                let reconnected = ever_connected;
                ever_connected = true;
                // Heal bars closed while disconnected on a separate worker so the socket starts
                // streaming immediately: the REST refetch must never block State::Live or the
                // read loop. Its GapHistory message is merged on the UI thread without
                // rewriting existing closed bars.
                if trade_bars {
                    // Tick panes always announce and start the trade overlap refetch on the
                    // socket worker (first open and every reconnect) before State::Live or
                    // any trade frame, so the UI buffers live trades until the refetch lands
                    // and merges both batches chronologically with deduplication.
                    initial_gap.claimed.store(true, Ordering::SeqCst);
                    initial_gap.socket_opened.store(true, Ordering::SeqCst);
                    let trade_history = adapter.descriptor().trade_history();
                    if trade_history.supports_history() {
                        let limit = tick_history_limit(adapter.as_ref(), LIVE_INITIAL_TICK_TRADES);
                        if limit > 0 {
                            gap_seq = gap_seq.saturating_add(1);
                            let gap_id = gap_seq;
                            if sender
                                .send(LiveMessage::TickGapStarted {
                                    conn_id,
                                    pane,
                                    gap_id,
                                })
                                .is_err()
                            {
                                let _ = socket.close();
                                return;
                            }
                            spawn_gap_refetch(GapRefetchWorker {
                                sender: sender.clone(),
                                adapter: Arc::clone(&adapter),
                                series: series.clone(),
                                pane,
                                conn_id,
                                token: token.clone(),
                                client: Arc::clone(&client),
                                hook: Arc::clone(&hook),
                                extra_threads: Arc::clone(&extra_threads),
                                retry_base_ms: options.backoff_base_ms,
                                retry_max_ms: options.backoff_max_ms,
                                limit,
                                trade_bars: true,
                                gap_id,
                            });
                        }
                    } else if reconnected {
                        let _ = sender.send(LiveMessage::TickGapUnavailable {
                            conn_id,
                            pane,
                            detail: adapter.descriptor().trade_history_note().to_owned(),
                        });
                    }
                } else if reconnected {
                    // A reconnect refetch supersedes the initial-open check when the history is
                    // already known; when history is still pending the manager keeps its
                    // pending initial check so it can heal once `last_closed` lands.
                    if last_closed.load(Ordering::SeqCst) != i64::MIN {
                        initial_gap.claimed.store(true, Ordering::SeqCst);
                    }
                    if let Some(limit) =
                        gap_refetch_limit(adapter.as_ref(), &series, true, &last_closed, &clock_ms)
                    {
                        spawn_gap_refetch(GapRefetchWorker {
                            sender: sender.clone(),
                            adapter: Arc::clone(&adapter),
                            series: series.clone(),
                            pane,
                            conn_id,
                            token: token.clone(),
                            client: Arc::clone(&client),
                            hook: Arc::clone(&hook),
                            extra_threads: Arc::clone(&extra_threads),
                            retry_base_ms: options.backoff_base_ms,
                            retry_max_ms: options.backoff_max_ms,
                            limit,
                            trade_bars: false,
                            gap_id: 0,
                        });
                    }
                } else {
                    // First connection: the initial-open gap check runs on the manager once
                    // both this open socket and the REST history (`last_closed`) are known.
                    initial_gap.socket_opened.store(true, Ordering::SeqCst);
                }
                if token.is_cancelled() {
                    let _ = socket.close();
                    return;
                }
                if sender
                    .send(LiveMessage::State {
                        conn_id,
                        pane,
                        state: PaneFeedState::Live,
                    })
                    .is_err()
                {
                    return;
                }
                let idle_wait = keepalive.map_or(IDLE_READ_WAIT, |(_, interval)| interval);
                let mut next_keepalive = Instant::now() + idle_wait;
                loop {
                    if token.is_cancelled() {
                        let _ = socket.close();
                        return;
                    }
                    let wait = if keepalive.is_some() {
                        let now = Instant::now();
                        if now >= next_keepalive {
                            if let Some((text, interval)) = keepalive {
                                if socket.send_text(text).is_err() {
                                    if token.is_cancelled() {
                                        return;
                                    }
                                    break;
                                }
                                next_keepalive = Instant::now() + interval;
                            }
                            continue;
                        }
                        next_keepalive.saturating_duration_since(now)
                    } else {
                        IDLE_READ_WAIT
                    };
                    match socket.read_message_timeout(wait) {
                        Ok(Some(WsMessage::Text(text))) => {
                            // Receipt instant of the venue frame: captured before parsing so
                            // latency probes can separate network delay from app processing.
                            let received_at = Instant::now();
                            if let Some((_, interval)) = keepalive {
                                next_keepalive = Instant::now() + interval;
                            }
                            if trade_bars {
                                match adapter.parse_ws_trades(&series, &text) {
                                    Ok(trades) => {
                                        if !trades.is_empty() {
                                            let count = trades.len() as u64;
                                            if sender
                                                .send(LiveMessage::Trades {
                                                    conn_id,
                                                    pane,
                                                    series: series.clone(),
                                                    trades,
                                                    received_at,
                                                })
                                                .is_err()
                                            {
                                                return;
                                            }
                                            queued_updates.fetch_add(count, Ordering::SeqCst);
                                        }
                                    }
                                    Err(error) => {
                                        let detail = truncate_detail(error.message());
                                        if sender
                                            .send(LiveMessage::ProtocolIssue {
                                                conn_id,
                                                pane,
                                                detail,
                                            })
                                            .is_err()
                                        {
                                            return;
                                        }
                                    }
                                }
                            } else {
                                match adapter.handle_ws_message(&series, &text) {
                                    Ok(updates) => {
                                        if !updates.is_empty() {
                                            let count = updates.len() as u64;
                                            if sender
                                                .send(LiveMessage::Updates {
                                                    conn_id,
                                                    pane,
                                                    series: series.clone(),
                                                    updates,
                                                    received_at,
                                                })
                                                .is_err()
                                            {
                                                return;
                                            }
                                            queued_updates.fetch_add(count, Ordering::SeqCst);
                                        }
                                    }
                                    Err(error) => {
                                        let detail = truncate_detail(error.message());
                                        if sender
                                            .send(LiveMessage::ProtocolIssue {
                                                conn_id,
                                                pane,
                                                detail,
                                            })
                                            .is_err()
                                        {
                                            return;
                                        }
                                    }
                                }
                            }
                        }
                        Ok(Some(WsMessage::Close { code: _, reason: _ })) => {
                            // The venue closed the stream (normal rotation, idle timeout or
                            // policy close): reconnect with backoff while the pane is active.
                            break;
                        }
                        Ok(Some(WsMessage::Ping(_)))
                        | Ok(Some(WsMessage::Pong(_)))
                        | Ok(Some(WsMessage::Binary(_))) => {
                            // Any traffic resets the idle keepalive timer.
                            if let Some((_, interval)) = keepalive {
                                next_keepalive = Instant::now() + interval;
                            }
                        }
                        Ok(None) => {
                            // Idle read timeout: loop to send due keepalive text or notice cancel.
                        }
                        Err(_) => {
                            if token.is_cancelled() {
                                return;
                            }
                            break;
                        }
                    }
                }
            }
            Err(error) => {
                if token.is_cancelled() {
                    return;
                }
                if is_fatal_connect_error(&error) {
                    // Configuration/unsupported-endpoint failures cannot heal by retrying:
                    // report an explicit OFFLINE state and stop this socket worker.
                    let _ = sender.send(LiveMessage::Fatal {
                        conn_id,
                        pane,
                        detail: truncate_detail(&format!("unsupported live endpoint: {error}")),
                    });
                    return;
                }
            }
        }
        if token.is_cancelled() {
            return;
        }
        // Transient network/socket failures retry for as long as the pane feed stays active:
        // the pane reports Reconnecting { attempt } truthfully (immediately, before the
        // backoff wait) and the attempt counter resets on the next successful connection.
        // There is no permanent give-up here.
        failures = failures.saturating_add(1);
        if sender
            .send(LiveMessage::State {
                conn_id,
                pane,
                state: PaneFeedState::Reconnecting { attempt: failures },
            })
            .is_err()
        {
            return;
        }
        let delay = backoff_delay_ms(failures, options.backoff_base_ms, options.backoff_max_ms);
        if !sleep_cancellable(&token, delay) {
            return;
        }
    }
}

/// Spawns a detached-from-socket gap-refetch worker that shares the manager's HTTP client,
/// venue adapter and cancellation token. The worker reports back through
/// `LiveMessage::GapHistory`.
///
/// A failed refetch is reported (so the pane shows the detail) and retried with the same
/// capped exponential backoff as reconnect attempts until it succeeds or the pane feed is
/// cancelled. Socket reads are never blocked while the gap is being healed.
fn spawn_gap_refetch(worker: GapRefetchWorker) {
    let GapRefetchWorker {
        sender,
        adapter,
        series,
        pane,
        conn_id,
        token,
        client,
        hook,
        extra_threads,
        retry_base_ms,
        retry_max_ms,
        limit,
        trade_bars,
        gap_id,
    } = worker;
    let spawned = thread::Builder::new()
        .name(format!("ochart-live-gap-{pane}"))
        .spawn(move || {
            hook.on_work(WorkKind::LiveHistory);
            let mut failures: u32 = 0;
            loop {
                if token.is_cancelled() {
                    return;
                }
                let started = Instant::now();
                if trade_bars {
                    let result = adapter
                        .fetch_trade_history(&client, &series, limit, None, &token)
                        .map_err(|error| error.message().to_owned());
                    if token.is_cancelled() {
                        return;
                    }
                    let elapsed_ms = started.elapsed().as_millis();
                    match result {
                        Ok(trades) => {
                            let _ = sender.send(LiveMessage::TickGap {
                                conn_id,
                                pane,
                                series: series.clone(),
                                gap_id,
                                trades,
                                error: None,
                                elapsed_ms,
                            });
                            return;
                        }
                        Err(error) => {
                            let _ = sender.send(LiveMessage::TickGap {
                                conn_id,
                                pane,
                                series: series.clone(),
                                gap_id,
                                trades: Vec::new(),
                                error: Some(truncate_detail(&error)),
                                elapsed_ms,
                            });
                        }
                    }
                } else {
                    let result = adapter
                        .fetch_history(&client, &series, limit, None, &token)
                        .map_err(|error| error.message().to_owned());
                    if token.is_cancelled() {
                        return;
                    }
                    let elapsed_ms = started.elapsed().as_millis();
                    match result {
                        Ok(updates) => {
                            let _ = sender.send(LiveMessage::GapHistory {
                                conn_id,
                                pane,
                                series: series.clone(),
                                updates,
                                error: None,
                                elapsed_ms,
                            });
                            return;
                        }
                        Err(error) => {
                            let _ = sender.send(LiveMessage::GapHistory {
                                conn_id,
                                pane,
                                series: series.clone(),
                                updates: Vec::new(),
                                error: Some(truncate_detail(&error)),
                                elapsed_ms,
                            });
                        }
                    }
                }
                failures = failures.saturating_add(1);
                let delay = backoff_delay_ms(failures, retry_base_ms, retry_max_ms);
                if !sleep_cancellable(&token, delay) {
                    return;
                }
            }
        });
    if let Ok(handle) = spawned
        && let Ok(mut handles) = extra_threads.lock()
    {
        handles.push(handle);
    }
}

/// Sizes the REST gap refetch when a live socket (re)connects and may have missed bars.
///
/// On a reconnect the fetch always runs; on the first connection (evaluated by the manager
/// once the socket has opened and the REST history and app clock are known) it runs only when
/// at least one bar should already have closed since the last known closed bar (gap between the
/// initial history fetch and the first live frame). The requested limit covers the bars that
/// should have closed since the last closed bar plus a small margin, clamped to the adapter's
/// history depth. Returns `None` when no refetch is needed.
fn gap_refetch_limit(
    adapter: &dyn VenueAdapter,
    series: &SeriesKey,
    reconnected: bool,
    last_closed: &AtomicI64,
    clock_ms: &AtomicI64,
) -> Option<usize> {
    let timeframe = series.timeframe();
    let duration_ms = timeframe.duration_ms()?;
    let duration = duration_ms.max(1);
    let now = clock_ms.load(Ordering::Relaxed);
    let last = last_closed.load(Ordering::Relaxed);
    let has_last = last != i64::MIN;
    let gap_exists = has_last && now.saturating_sub(last) >= duration.saturating_mul(2);
    if !reconnected && !gap_exists {
        return None;
    }
    let cap = adapter.max_history_bars(timeframe).max(1);
    let limit = if has_last && now > last {
        let elapsed = i128::from(now) - i128::from(last);
        let missing = usize::try_from(elapsed / i128::from(duration)).unwrap_or(usize::MAX);
        missing
            .saturating_add(GAP_REFETCH_MARGIN_BARS)
            .max(2)
            .min(cap)
    } else {
        GAP_REFETCH_MARGIN_BARS.max(2).min(cap)
    };
    Some(limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fatal_connect_errors_are_limited_to_configuration_and_unsupported_kinds() {
        for kind in [
            NetErrorKind::InvalidUrl,
            NetErrorKind::InvalidRequest,
            NetErrorKind::Unsupported,
        ] {
            assert!(
                is_fatal_connect_error(&NetError::new(kind, "configuration")),
                "{kind:?} must be fatal"
            );
        }
        for kind in [
            NetErrorKind::Dns,
            NetErrorKind::Connect,
            NetErrorKind::Io,
            NetErrorKind::Timeout,
            NetErrorKind::Tls,
            NetErrorKind::Protocol,
            NetErrorKind::RedirectLimit,
            NetErrorKind::ResponseTooLarge,
            NetErrorKind::FrameTooLarge,
            NetErrorKind::Handshake,
            NetErrorKind::Closed,
            NetErrorKind::Internal,
        ] {
            assert!(
                !is_fatal_connect_error(&NetError::new(kind, "transient")),
                "{kind:?} must retry while the pane is active"
            );
        }
    }

    #[test]
    fn backoff_delay_doubles_from_base_and_is_capped() {
        assert_eq!(backoff_delay_ms(1, 250, 5_000), 250);
        assert_eq!(backoff_delay_ms(2, 250, 5_000), 500);
        assert_eq!(backoff_delay_ms(5, 250, 5_000), 4_000);
        assert_eq!(backoff_delay_ms(6, 250, 5_000), 5_000);
        assert_eq!(backoff_delay_ms(40, 250, 5_000), 5_000);
        assert_eq!(backoff_delay_ms(u32::MAX, 250, 5_000), 5_000);
        // A maximum below the base never shrinks the base delay.
        assert_eq!(backoff_delay_ms(1, 300, 100), 300);
        assert_eq!(backoff_delay_ms(3, 300, 100), 300);
        assert_eq!(backoff_delay_ms(2, 20, 100), 40);
    }

    fn closed(time: i64, close: f64) -> ClosedBar {
        ClosedBar::new(time, close - 1.0, close + 1.0, close - 1.5, close, 10.0).expect("closed")
    }

    fn forming(time: i64, close: f64) -> FormingBar {
        FormingBar::new(time, close - 1.0, close + 1.0, close - 1.5, close, 5.0).expect("forming")
    }

    #[test]
    fn apply_batch_returns_only_the_delta_and_reports_duplicates_and_rejections() {
        use ochart_core::Timeframe;
        let mut manager = LiveFeedManager::new(
            Arc::new(Wave1AdapterProvider),
            Arc::new(crate::probe::NoopHook),
            LiveFeedOptions::default(),
        );
        let series = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).expect("series");
        const MINUTE: i64 = 60_000;
        manager
            .insert_history(
                0,
                series.clone(),
                vec![
                    BarUpdate::Closed(series.clone(), closed(0, 100.0)),
                    BarUpdate::Closed(series.clone(), closed(MINUTE, 101.0)),
                ],
            )
            .expect("history");
        // No live series on pane 1.
        let empty = manager.apply_batch(
            1,
            &[BarUpdate::Closed(series.clone(), closed(2 * MINUTE, 102.0))],
        );
        assert!(!empty.has_series);
        assert!(!empty.changed);
        assert!(empty.closed.is_empty());
        // One batch: duplicate, forming, finalizing closed, stale forming and conflicting closed.
        let batch = manager.apply_batch(
            0,
            &[
                BarUpdate::Closed(series.clone(), closed(MINUTE, 101.0)),
                BarUpdate::Forming(series.clone(), forming(2 * MINUTE, 102.5)),
                BarUpdate::Closed(series.clone(), closed(2 * MINUTE, 103.0)),
                BarUpdate::Forming(series.clone(), forming(2 * MINUTE, 102.0)),
                BarUpdate::Closed(series.clone(), closed(MINUTE, 999.0)),
                BarUpdate::Closed(series.clone(), closed(3 * MINUTE, 104.0)),
                BarUpdate::Forming(series.clone(), forming(4 * MINUTE, 105.0)),
                BarUpdate::Forming(series.clone(), forming(3 * MINUTE + 1, 104.5)),
                BarUpdate::Closed(series.clone(), closed(2 * MINUTE, 103.0)),
            ],
        );
        assert!(batch.has_series);
        assert!(batch.changed);
        assert!(batch.forming_updated);
        assert_eq!(
            batch.closed,
            vec![closed(2 * MINUTE, 103.0), closed(3 * MINUTE, 104.0)]
        );
        assert_eq!(batch.last_closed_time(), Some(3 * MINUTE));
        assert_eq!(batch.forming, Some(forming(4 * MINUTE, 105.0)));
        assert_eq!(batch.evicted_closed, 0);
        assert_eq!(batch.duplicates, 2);
        assert_eq!(
            batch.rejected,
            vec![
                String::from("forming bar not newer than closed history"),
                String::from("conflicting closed bar"),
                String::from("out-of-order forming bar"),
            ]
        );
        // A batch of only duplicates changes nothing and does not re-read the forming bar.
        let duplicate = manager.apply_batch(
            0,
            &[
                BarUpdate::Closed(series.clone(), closed(3 * MINUTE, 104.0)),
                BarUpdate::Forming(series.clone(), forming(4 * MINUTE, 105.0)),
            ],
        );
        assert!(duplicate.has_series);
        assert!(!duplicate.changed);
        assert!(!duplicate.forming_updated);
        assert_eq!(duplicate.duplicates, 2);
        assert!(duplicate.closed.is_empty());
        assert!(duplicate.rejected.is_empty());
        assert_eq!(duplicate.forming, None);
        // Updates for another series are rejected without touching the stored series.
        let other = SeriesKey::new("BINANCE", "ETHUSDT", Timeframe::M1).expect("other series");
        let mismatch = manager.apply_batch(0, &[BarUpdate::Closed(other, closed(5 * MINUTE, 1.0))]);
        assert!(mismatch.has_series);
        assert!(!mismatch.changed);
        assert_eq!(
            mismatch.rejected,
            vec![String::from("update belongs to another series")]
        );
    }

    #[test]
    fn spot_and_perpetual_streams_and_batches_are_strictly_separated() {
        use ochart_core::{MarketType, Timeframe};
        let mut manager = LiveFeedManager::new(
            Arc::new(Wave1AdapterProvider),
            Arc::new(crate::probe::NoopHook),
            LiveFeedOptions::default(),
        );
        let spot = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).expect("spot");
        let perp = SeriesKey::for_market(
            "BINANCE",
            MarketType::Perpetual,
            "BTCUSDT",
            None,
            Timeframe::M1,
        )
        .expect("perp");
        assert_ne!(spot, perp);
        const MINUTE: i64 = 60_000;
        manager
            .insert_history(
                0,
                spot.clone(),
                vec![BarUpdate::Closed(spot.clone(), closed(0, 100.0))],
            )
            .expect("spot history");
        manager
            .insert_history(
                1,
                perp.clone(),
                vec![BarUpdate::Closed(perp.clone(), closed(0, 200.0))],
            )
            .expect("perp history");
        // Spot updates on the perp pane and perp updates on the spot pane are rejected.
        let cross =
            manager.apply_batch(0, &[BarUpdate::Closed(perp.clone(), closed(MINUTE, 999.0))]);
        assert!(cross.has_series);
        assert!(!cross.changed);
        assert_eq!(
            cross.rejected,
            vec![String::from("update belongs to another series")]
        );
        let cross =
            manager.apply_batch(1, &[BarUpdate::Closed(spot.clone(), closed(MINUTE, 999.0))]);
        assert!(cross.has_series);
        assert!(!cross.changed);
        assert_eq!(
            cross.rejected,
            vec![String::from("update belongs to another series")]
        );
        // Own-market updates still apply normally.
        let own = manager.apply_batch(0, &[BarUpdate::Closed(spot.clone(), closed(MINUTE, 101.0))]);
        assert_eq!(own.closed, vec![closed(MINUTE, 101.0)]);
        let own = manager.apply_batch(1, &[BarUpdate::Closed(perp.clone(), closed(MINUTE, 201.0))]);
        assert_eq!(own.closed, vec![closed(MINUTE, 201.0)]);
    }
}
