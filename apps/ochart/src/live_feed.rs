//! Live venue feeds: history fetch on a worker thread and WebSocket streaming on a dedicated
//! I/O thread per pane, with cooperative cancellation on pane changes, bounded reconnect with
//! exponential backoff and resubscribe, SeriesStore validation, explicit per-pane feed states
//! and an injectable adapter provider so tests can point adapters at local mock servers.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use ochart_adapters::{AdapterRegistry, VenueAdapter};
use ochart_core::{BarUpdate, ClosedBar, FormingBar, SeriesKey};
use ochart_data::{ApplyOutcome, RejectReason, SeriesStore};
use ochart_net::{CancelToken, HttpClient, WsMessage};

use crate::probe::{WorkHook, WorkKind};
use crate::state::{MAX_PANES, PaneFeedState, VenueInfo};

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
            threads: Vec::new(),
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
    }

    /// Starts a history fetch for `pane` on a named worker thread. Cancels any previous feed
    /// for the pane first. Returns the new connection id or a plain-language error.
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
            .provider
            .adapter(venue)
            .ok_or_else(|| format!("Venue {venue} adapter is not available."))?;
        let cap = adapter.max_history_bars(series.timeframe()).max(1);
        let limit = requested_bars.min(cap).max(1);
        let conn_id = self.conn_seq;
        self.conn_seq = self.conn_seq.wrapping_add(1).max(1);
        let token = CancelToken::new();
        self.cancels[pane] = Some(token.clone());
        self.active_conns[pane] = Some(conn_id);
        self.stores[pane] = None;
        let sender = self.sender.clone();
        let hook = Arc::clone(&self.hook);
        let venue_owned = venue.to_owned();
        let worker_series = series.clone();
        let handle = thread::Builder::new()
            .name(format!("ochart-live-hist-{pane}"))
            .spawn(move || {
                hook.on_work(WorkKind::LiveHistory);
                let started = Instant::now();
                let client = HttpClient::new();
                let result = adapter
                    .fetch_history(&client, &worker_series, limit, None, &token)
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
        Ok(conn_id)
    }

    /// Starts WebSocket streaming for an already-requested connection after its history loaded.
    pub fn start_live(
        &mut self,
        pane: usize,
        conn_id: u64,
        series: SeriesKey,
        venue: &str,
    ) -> Result<(), String> {
        if pane >= MAX_PANES || self.active_conns[pane] != Some(conn_id) {
            return Err(String::from("live feed connection is no longer current"));
        }
        let Some(token) = self.cancels[pane].clone() else {
            return Err(String::from("live feed was cancelled"));
        };
        let adapter = self
            .provider
            .adapter(venue)
            .ok_or_else(|| format!("Venue {venue} adapter is not available."))?;
        let subscription = adapter
            .live_subscription(&series)
            .map_err(|error| error.message().to_owned())?;
        let sender = self.sender.clone();
        let options = self.options;
        let handle = thread::Builder::new()
            .name(format!("ochart-live-ws-{pane}"))
            .spawn(move || {
                live_socket_loop(
                    sender,
                    adapter,
                    subscription,
                    series,
                    pane,
                    conn_id,
                    options,
                    token,
                );
            })
            .map_err(|error| format!("failed to spawn live socket worker: {error}"))?;
        self.threads.push(handle);
        Ok(())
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
        self.stores[pane] = Some(PaneSeries { series, store });
        Ok(history)
    }

    /// Applies one live update through the pane's `SeriesStore` (validating ordering, duplicates
    /// and forming/closed replacement in the data layer).
    pub fn apply_update(&mut self, pane: usize, update: &BarUpdate) -> LiveApply {
        let Some(slot) = self.stores.get_mut(pane) else {
            return LiveApply::NoSeries;
        };
        let Some(entry) = slot.as_mut() else {
            return LiveApply::NoSeries;
        };
        if update.series() != &entry.series {
            return LiveApply::Rejected(String::from("update belongs to another series"));
        }
        let before = entry.store.snapshot(&entry.series);
        let old_last_time = before
            .as_ref()
            .and_then(|snapshot| snapshot.last_closed().map(|bar| bar.time()));
        let is_forming = update.is_forming();
        match entry.store.apply_update(update) {
            ApplyOutcome::Applied(_) => {
                let Some(snapshot) = entry.store.snapshot(&entry.series) else {
                    return LiveApply::NoSeries;
                };
                if is_forming {
                    match snapshot.forming {
                        Some(bar) => LiveApply::Forming(bar),
                        None => LiveApply::Duplicate,
                    }
                } else {
                    let newly_closed: Vec<ClosedBar> = snapshot
                        .bars
                        .iter()
                        .filter(|bar| old_last_time.is_none_or(|last| bar.time() > last))
                        .cloned()
                        .collect();
                    LiveApply::Closed {
                        bars: snapshot.bars.clone(),
                        forming: snapshot.forming,
                        newly_closed,
                    }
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
        self.stores[pane] = Some(PaneSeries { series, store });
    }

    /// Drains finished live-feed messages without blocking.
    pub fn poll(&mut self) -> Vec<LiveMessage> {
        let messages: Vec<LiveMessage> = self.receiver.try_iter().collect();
        for message in &messages {
            if matches!(message, LiveMessage::History { .. }) {
                self.pending_history = self.pending_history.saturating_sub(1);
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
    }
}

impl Drop for LiveFeedManager {
    fn drop(&mut self) {
        self.cancel_all();
        let _ = self.threads.drain(..);
    }
}

fn truncate_detail(text: &str) -> String {
    let mut out: String = text.chars().filter(|c| !c.is_control()).take(180).collect();
    if text.chars().count() > 180 {
        out.push('…');
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn live_socket_loop(
    sender: Sender<LiveMessage>,
    adapter: Arc<dyn VenueAdapter>,
    subscription: ochart_adapters::LiveSubscription,
    series: SeriesKey,
    pane: usize,
    conn_id: u64,
    options: LiveFeedOptions,
    token: CancelToken,
) {
    let mut failures: u32 = 0;
    #[allow(unused_assignments)]
    let mut last_error = String::from("connection closed");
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
                loop {
                    if token.is_cancelled() {
                        let _ = socket.close();
                        return;
                    }
                    match socket.read_message() {
                        Ok(WsMessage::Text(text)) => {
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
                        Ok(WsMessage::Close { code, reason }) => {
                            last_error = match code {
                                Some(code) => {
                                    format!("venue closed the stream (code {code} {reason})")
                                }
                                None => String::from("venue closed the stream"),
                            };
                            break;
                        }
                        Ok(WsMessage::Ping(_))
                        | Ok(WsMessage::Pong(_))
                        | Ok(WsMessage::Binary(_)) => {}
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
            thread::sleep(std::time::Duration::from_millis(step));
            slept += step;
        }
    }
}
