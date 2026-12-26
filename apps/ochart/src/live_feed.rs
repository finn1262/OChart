//! Live venue feeds: history fetch and WebSocket streaming start in parallel on dedicated
//! worker threads per pane, sharing one long-lived keep-alive `HttpClient` and one adapter
//! instance per venue (connection pool and rate-limiter state survive across fetches). Pane
//! changes cancel both workers cooperatively; reconnects use bounded exponential backoff and
//! resubscribe; REST gap healing after a reconnect runs on its own worker so socket reads are
//! never blocked; updates are validated through `SeriesStore`; feed states are explicit per
//! pane and the adapter provider is injectable so tests can point adapters at local mock
//! servers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ochart_adapters::{AdapterRegistry, VenueAdapter};
use ochart_core::{BarUpdate, ClosedBar, FormingBar, SeriesKey};
use ochart_data::{ApplyOutcome, MergePolicy, RejectReason, SeriesStore, merge_history};
use ochart_net::{CancelToken, HttpClient, WsMessage};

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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveFeedOptions {
    /// No valid live data for this long (using the app tick clock) marks the feed `STALE`.
    pub stale_after_ms: i64,
    /// Data lag behind the app clock beyond this marks the feed `DELAYED`.
    pub delayed_after_ms: i64,
    /// Base reconnect backoff in milliseconds.
    pub backoff_base_ms: u64,
    /// Maximum reconnect backoff in milliseconds.
    pub backoff_max_ms: u64,
    /// Maximum consecutive reconnect attempts after a disconnect before giving up.
    pub max_attempts: u32,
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
            max_attempts: 5,
            connect_timeout_ms: 10_000,
            keepalive_override_ms: None,
        }
    }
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
                rate_limit,
                symbols: adapter
                    .default_symbols()
                    .into_iter()
                    .map(|symbol| symbol.symbol().to_owned())
                    .collect(),
                supports_history: descriptor.supports_history(),
                supports_live: descriptor.supports_live(),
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
        /// Bar updates in venue order.
        updates: Vec<BarUpdate>,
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
    /// Reconnect attempts exhausted; the feed is offline.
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
}

/// Result of merging REST gap history into a pane's live series on the UI thread.
#[derive(Clone, Debug, PartialEq)]
pub struct GapHeal {
    /// What changed in the pane's series (closed snapshot, or duplicate when nothing changed).
    pub apply: LiveApply,
    /// New closed bars added by the merge.
    pub added: usize,
    /// Overlapping timestamps whose fetched values differed from stored history (kept existing).
    pub conflicts: usize,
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

/// Outcome of applying one live update through the per-pane `SeriesStore`.
#[derive(Clone, Debug, PartialEq)]
pub enum LiveApply {
    /// Forming bar changed (never enters closed history).
    Forming(FormingBar),
    /// Closed bar(s) applied; snapshot carries the full normalized closed history and forming.
    Closed {
        /// Full normalized closed history after the update.
        bars: Vec<ClosedBar>,
        /// Current forming bar after the update (cleared when finalized).
        forming: Option<FormingBar>,
        /// Closed bars newly appended by this update.
        newly_closed: Vec<ClosedBar>,
    },
    /// Duplicate update, nothing changed.
    Duplicate,
    /// Update refused by the data layer (reason text).
    Rejected(String),
    /// No live history is registered for this pane.
    NoSeries,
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
            limit,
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
        let cap = adapter.max_history_bars(series.timeframe()).max(1);
        let limit = requested_bars.min(cap).max(1);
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
        let handle = thread::Builder::new()
            .name(format!("ochart-live-hist-{pane}"))
            .spawn(move || {
                hook.on_work(WorkKind::LiveHistory);
                let started = Instant::now();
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
            })
            .map_err(|error| format!("failed to spawn live history worker: {error}"))?;
        self.threads.push(handle);
        self.pending_history += 1;
        // Start the live socket immediately, in parallel with the REST history fetch. The
        // subscription is pure request configuration; a failure is reported as an explicit
        // per-pane error state once the history result is applied.
        match adapter.live_subscription(&series) {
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
        let history = LiveHistory {
            bars: snapshot.bars.clone(),
            forming: snapshot.forming,
        };
        let _ = outcome;
        let last = snapshot.bars.last().map(ClosedBar::time);
        self.stores[pane] = Some(PaneSeries { series, store });
        self.set_last_closed(pane, last);
        // If the socket already connected while this history was in flight, the initial-open
        // gap check can now run with a known last closed bar.
        self.try_initial_gap_refetch(pane);
        Ok(history)
    }

    /// Applies one live update through the pane's `SeriesStore` (validating ordering, duplicates
    /// and forming/closed replacement in the data layer).
    pub fn apply_update(&mut self, pane: usize, update: &BarUpdate) -> LiveApply {
        let Some(entry) = self.stores.get_mut(pane).and_then(|slot| slot.as_mut()) else {
            return LiveApply::NoSeries;
        };
        if update.series() != &entry.series {
            return LiveApply::Rejected(String::from("update belongs to another series"));
        }
        if update.is_forming() {
            // Forming updates only replace the provisional candle: no closed-history snapshot
            // or clone is needed, so high-rate ticks stay O(1) in the history length.
            return match entry.store.apply_update(update) {
                ApplyOutcome::Applied(_) => match entry.store.forming(&entry.series) {
                    Some(bar) => LiveApply::Forming(bar),
                    None => LiveApply::Duplicate,
                },
                ApplyOutcome::Duplicate => LiveApply::Duplicate,
                ApplyOutcome::Rejected(reason) => LiveApply::Rejected(reject_text(&reason)),
            };
        }
        let old_last_time = self
            .last_closed
            .get(pane)
            .map(|slot| slot.load(Ordering::Relaxed))
            .filter(|value| *value != i64::MIN);
        match entry.store.apply_update(update) {
            ApplyOutcome::Applied(_) => {
                let Some(snapshot) = entry.store.snapshot(&entry.series) else {
                    return LiveApply::NoSeries;
                };
                let last = snapshot.last_closed().map(ClosedBar::time);
                let newly_closed: Vec<ClosedBar> = snapshot
                    .bars
                    .iter()
                    .filter(|bar| old_last_time.is_none_or(|last| bar.time() > last))
                    .cloned()
                    .collect();
                self.set_last_closed(pane, last);
                LiveApply::Closed {
                    bars: snapshot.bars,
                    forming: snapshot.forming,
                    newly_closed,
                }
            }
            ApplyOutcome::Duplicate => LiveApply::Duplicate,
            ApplyOutcome::Rejected(reason) => LiveApply::Rejected(reject_text(&reason)),
        }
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
            apply: LiveApply::NoSeries,
            added: 0,
            conflicts: 0,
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
        let Some(snapshot) = store.snapshot(&series) else {
            return none;
        };
        let changed = snapshot.bars != existing.bars || snapshot.forming != existing.forming;
        let newly_closed: Vec<ClosedBar> = snapshot
            .bars
            .iter()
            .filter(|bar| old_last.is_none_or(|last| bar.time() > last))
            .cloned()
            .collect();
        let apply = if changed {
            LiveApply::Closed {
                bars: snapshot.bars.clone(),
                forming: snapshot.forming,
                newly_closed,
            }
        } else {
            LiveApply::Duplicate
        };
        let last = snapshot.bars.last().map(ClosedBar::time);
        entry.store = store;
        self.set_last_closed(pane, last);
        GapHeal {
            apply,
            added: merged.added,
            conflicts: merged.conflicts.len(),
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
        let cap = adapter.max_history_bars(series.timeframe()).max(1);
        let limit = limit.clamp(1, cap);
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
                LiveMessage::History { .. } => {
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
    limit: usize,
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
    } = worker;
    let mut failures: u32 = 0;
    let mut ever_connected = false;
    #[allow(unused_assignments)]
    let mut last_error = String::from("connection closed");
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
        let state = if failures == 0 {
            PaneFeedState::Connecting
        } else {
            PaneFeedState::Reconnecting { attempt: failures }
        };
        if sender
            .send(LiveMessage::State {
                conn_id,
                pane,
                state,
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
                if reconnected {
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
                            limit,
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
                                if let Err(error) = socket.send_text(text) {
                                    if token.is_cancelled() {
                                        return;
                                    }
                                    last_error = format!("keepalive send failed: {error}");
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
                            if let Some((_, interval)) = keepalive {
                                next_keepalive = Instant::now() + interval;
                            }
                            match adapter.handle_ws_message(&series, &text) {
                                Ok(updates) => {
                                    if !updates.is_empty()
                                        && sender
                                            .send(LiveMessage::Updates {
                                                conn_id,
                                                pane,
                                                updates,
                                            })
                                            .is_err()
                                    {
                                        return;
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
                        Ok(Some(WsMessage::Close { code, reason })) => {
                            last_error = match code {
                                Some(code) => {
                                    format!("venue closed the stream (code {code} {reason})")
                                }
                                None => String::from("venue closed the stream"),
                            };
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
                        Err(error) => {
                            if token.is_cancelled() {
                                return;
                            }
                            last_error = format!("connection error: {error}");
                            break;
                        }
                    }
                }
            }
            Err(error) => {
                if token.is_cancelled() {
                    return;
                }
                last_error = format!("connect failed: {error}");
            }
        }
        if token.is_cancelled() {
            return;
        }
        failures = failures.saturating_add(1);
        if failures > options.max_attempts {
            let _ = sender.send(LiveMessage::Fatal {
                conn_id,
                pane,
                detail: truncate_detail(&last_error),
            });
            return;
        }
        let exponent = failures.saturating_sub(1).min(20);
        let delay = options
            .backoff_base_ms
            .saturating_mul(1u64 << exponent)
            .min(options.backoff_max_ms.max(options.backoff_base_ms));
        let mut slept = 0u64;
        while slept < delay {
            if token.is_cancelled() {
                return;
            }
            let step = 20u64.min(delay - slept);
            thread::sleep(Duration::from_millis(step));
            slept += step;
        }
    }
}

/// Spawns a detached-from-socket gap-refetch worker that shares the manager's HTTP client,
/// venue adapter and cancellation token. The worker reports back through `LiveMessage::GapHistory`.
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
        limit,
    } = worker;
    let spawned = thread::Builder::new()
        .name(format!("ochart-live-gap-{pane}"))
        .spawn(move || {
            hook.on_work(WorkKind::LiveHistory);
            let started = Instant::now();
            let result = adapter
                .fetch_history(&client, &series, limit, None, &token)
                .map_err(|error| error.message().to_owned());
            if token.is_cancelled() {
                return;
            }
            let elapsed_ms = started.elapsed().as_millis();
            let (updates, error) = match result {
                Ok(updates) => (updates, None),
                Err(error) => (Vec::new(), Some(truncate_detail(&error))),
            };
            let _ = sender.send(LiveMessage::GapHistory {
                conn_id,
                pane,
                updates,
                error,
                elapsed_ms,
            });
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
    let duration = timeframe.duration_ms().max(1);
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
