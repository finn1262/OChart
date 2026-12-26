//! Data-source clock synchronisation and candle-close countdown computation.
//!
//! The countdown under the last-price label must match the venue's clock, not the PC's. The
//! engine never reads a clock: this module samples the venue server-time endpoint through the
//! adapter source-clock helper on a background thread, stores the offset per venue
//! (`server_ms - local_midpoint_ms`), and the app computes each pane's remaining milliseconds
//! from the source clock (demo panes use the deterministic demo clock; dataset panes and replay
//! hide the countdown; live panes fall back to the local clock when no venue sample succeeded).
//!
//! Nothing here blocks the UI thread: requests run on named `ochart-clock-<venue>` worker
//! threads and report through an mpsc channel drained by the app tick.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use ochart_core::Timeframe;
use ochart_net::{CancelToken, HttpClient};

use crate::live_feed::AdapterProvider;
use crate::probe::{WorkHook, WorkKind};

/// Refresh interval for a successful venue clock sample (60 seconds).
pub const SOURCE_CLOCK_REFRESH_MS: i64 = 60_000;
/// Retry interval after a failed sample (15 seconds).
pub const SOURCE_CLOCK_RETRY_MS: i64 = 15_000;

/// Local wall-clock milliseconds since the Unix epoch (0 if the system clock is before 1970).
pub fn local_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

/// Remaining milliseconds until the candle of `timeframe` closes at `source_now_ms`.
///
/// Buckets are UTC epoch-aligned (`bucket_start` + timeframe duration; weekly buckets start
/// Thursday 00:00 UTC), so the clock bucket containing `source_now_ms` closes at
/// `bucket_start(source_now_ms) + duration`. When the pane's forming bar belongs to the next
/// bucket (the venue opened a new candle slightly before the estimated source clock rolled
/// over, at most one timeframe ahead), that forming bucket's close is used instead so the
/// countdown follows the actual forming candle. A stale forming bar (already closed at
/// `source_now_ms`) or one more than one timeframe ahead is ignored. Returns `None` only for
/// unrepresentable timestamps near `i64::MIN/MAX`; otherwise the result is positive.
pub fn countdown_remaining_ms(
    timeframe: Timeframe,
    source_now_ms: i64,
    forming_open_ms: Option<i64>,
) -> Option<i64> {
    let duration = timeframe.duration_ms()?;
    let bucket_end = |time: i64| -> Option<i64> {
        timeframe
            .bucket_start(time)
            .and_then(|start| start.checked_add(duration))
    };
    let mut end = bucket_end(source_now_ms)?;
    if let Some(open) = forming_open_ms
        && let Some(forming_end) = bucket_end(open)
        && forming_end > end
        && forming_end > source_now_ms
        && forming_end
            .checked_sub(end)
            .is_some_and(|ahead| ahead <= duration)
    {
        end = forming_end;
    }
    end.checked_sub(source_now_ms)
        .filter(|remaining| *remaining > 0)
}

/// Last known clock relationship for one venue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VenueClock {
    /// Venue server clock minus local clock in milliseconds (positive = venue ahead).
    pub offset_ms: i64,
    /// True once at least one server sample succeeded.
    pub synced: bool,
    /// App clock timestamp (ms) of the last completed attempt, success or failure.
    pub last_attempt_ms: i64,
    /// App clock timestamp (ms) of the last successful sample.
    pub last_success_ms: Option<i64>,
    /// Last failure message (plain text, no secrets). Cleared on success.
    pub last_error: Option<String>,
}

/// Per-venue source clock offsets and attempt bookkeeping held on the UI thread.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceClockState {
    clocks: BTreeMap<String, VenueClock>,
}

fn venue_key(venue: &str) -> String {
    venue.trim().to_ascii_uppercase()
}

impl SourceClockState {
    /// Offset in milliseconds for `venue` (0 = local clock fallback when never sampled).
    pub fn offset_ms(&self, venue: &str) -> i64 {
        self.clocks
            .get(&venue_key(venue))
            .map(|clock| clock.offset_ms)
            .unwrap_or(0)
    }

    /// True when a venue server-time sample succeeded at least once.
    pub fn is_synced(&self, venue: &str) -> bool {
        self.clocks
            .get(&venue_key(venue))
            .is_some_and(|clock| clock.synced)
    }

    /// Recorded clock state for `venue`.
    pub fn venue_clock(&self, venue: &str) -> Option<&VenueClock> {
        self.clocks.get(&venue_key(venue))
    }

    /// Venue source time for a local app clock timestamp (local clock + venue offset).
    pub fn source_now_ms(&self, venue: &str, local_now_ms: i64) -> i64 {
        local_now_ms.saturating_add(self.offset_ms(venue))
    }

    /// True when `venue` needs a (re)sample at `local_now_ms`.
    pub fn is_due(&self, venue: &str, local_now_ms: i64) -> bool {
        let key = venue_key(venue);
        if key.is_empty() {
            return false;
        }
        match self.clocks.get(&key) {
            None => true,
            Some(clock) => {
                let interval = if clock.synced && clock.last_error.is_none() {
                    SOURCE_CLOCK_REFRESH_MS
                } else {
                    SOURCE_CLOCK_RETRY_MS
                };
                local_now_ms.saturating_sub(clock.last_attempt_ms) >= interval
            }
        }
    }

    /// Records a successful sample.
    pub fn record_success(&mut self, venue: &str, offset_ms: i64, now_ms: i64) {
        let key = venue_key(venue);
        if key.is_empty() {
            return;
        }
        let clock = self.clocks.entry(key).or_insert(VenueClock {
            offset_ms: 0,
            synced: false,
            last_attempt_ms: now_ms,
            last_success_ms: None,
            last_error: None,
        });
        clock.offset_ms = offset_ms;
        clock.synced = true;
        clock.last_attempt_ms = now_ms;
        clock.last_success_ms = Some(now_ms);
        clock.last_error = None;
    }

    /// Records a failed sample; the last successful offset (or 0 = local clock) stays in use.
    pub fn record_failure(&mut self, venue: &str, message: String, now_ms: i64) {
        let key = venue_key(venue);
        if key.is_empty() {
            return;
        }
        let clock = self.clocks.entry(key).or_insert(VenueClock {
            offset_ms: 0,
            synced: false,
            last_attempt_ms: now_ms,
            last_success_ms: None,
            last_error: None,
        });
        clock.last_attempt_ms = now_ms;
        clock.last_error = Some(message);
    }
}

/// Result reported by a source-clock worker thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceClockMessage {
    /// Sample succeeded; `offset_ms` = server clock minus local midpoint clock.
    Synced {
        /// Venue code.
        venue: String,
        /// Request sequence number.
        sequence: u64,
        /// Venue clock minus local clock in milliseconds.
        offset_ms: i64,
    },
    /// Sample failed (adapter missing, network/protocol error or cancellation).
    Failed {
        /// Venue code.
        venue: String,
        /// Request sequence number.
        sequence: u64,
        /// Plain-text reason.
        reason: String,
    },
}

/// Owns background venue-clock worker threads and their completion channel.
pub struct SourceClockManager {
    provider: Arc<dyn AdapterProvider>,
    hook: Arc<dyn WorkHook>,
    sender: Sender<SourceClockMessage>,
    receiver: Receiver<SourceClockMessage>,
    next_sequence: u64,
    pending: BTreeMap<String, (u64, CancelToken)>,
    threads: Vec<JoinHandle<()>>,
}

impl SourceClockManager {
    /// Creates the manager; workers are spawned lazily per request.
    pub fn new(provider: Arc<dyn AdapterProvider>, hook: Arc<dyn WorkHook>) -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            provider,
            hook,
            sender,
            receiver,
            next_sequence: 1,
            pending: BTreeMap::new(),
            threads: Vec::new(),
        }
    }

    /// True while a sample for `venue` is in flight.
    pub fn is_in_flight(&self, venue: &str) -> bool {
        self.pending.contains_key(&venue_key(venue))
    }

    /// Number of in-flight clock samples.
    pub fn pending_jobs(&self) -> usize {
        self.pending.len()
    }

    /// Schedules a background source-clock sample for `venue` unless one is already in flight.
    /// Returns the request sequence number when a worker was spawned.
    pub fn request(&mut self, venue: &str) -> Option<u64> {
        let key = venue_key(venue);
        if key.is_empty() || self.pending.contains_key(&key) {
            return None;
        }
        let sequence = self.next_sequence.max(1);
        self.next_sequence = sequence.wrapping_add(1).max(1);
        let provider = Arc::clone(&self.provider);
        let hook = Arc::clone(&self.hook);
        let sender = self.sender.clone();
        let cancel = CancelToken::new();
        let thread_cancel = cancel.clone();
        let thread_venue = key.clone();
        let thread_name = format!("ochart-clock-{}", key.to_ascii_lowercase());
        let spawned = thread::Builder::new().name(thread_name).spawn(move || {
            hook.on_work(WorkKind::SourceClock);
            let message = match sample_venue_offset(&*provider, &thread_venue, &thread_cancel) {
                Ok(offset_ms) => SourceClockMessage::Synced {
                    venue: thread_venue,
                    sequence,
                    offset_ms,
                },
                Err(reason) => SourceClockMessage::Failed {
                    venue: thread_venue,
                    sequence,
                    reason,
                },
            };
            let _ = sender.send(message);
        });
        match spawned {
            Ok(handle) => {
                self.pending.insert(key, (sequence, cancel));
                self.threads.push(handle);
                Some(sequence)
            }
            Err(_) => None,
        }
    }

    /// Drains finished worker messages without blocking.
    pub fn poll(&mut self) -> Vec<SourceClockMessage> {
        let messages: Vec<SourceClockMessage> = self.receiver.try_iter().collect();
        for message in &messages {
            let venue = match message {
                SourceClockMessage::Synced { venue, .. }
                | SourceClockMessage::Failed { venue, .. } => venue,
            };
            if let Some((pending_sequence, _)) = self.pending.get(venue)
                && *pending_sequence
                    == match message {
                        SourceClockMessage::Synced { sequence, .. }
                        | SourceClockMessage::Failed { sequence, .. } => *sequence,
                    }
            {
                self.pending.remove(venue);
            }
        }
        self.threads.retain(|handle| !handle.is_finished());
        messages
    }

    /// Cancels every in-flight sample and joins the worker threads (app shutdown).
    pub fn shutdown_and_join(&mut self) {
        for (_, cancel) in self.pending.values() {
            cancel.cancel();
        }
        self.pending.clear();
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
    }
}

impl Drop for SourceClockManager {
    fn drop(&mut self) {
        for (_, cancel) in self.pending.values() {
            cancel.cancel();
        }
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
    }
}

/// Samples a venue's server clock on a worker thread and returns `server_ms - local_midpoint_ms`.
fn sample_venue_offset(
    provider: &dyn AdapterProvider,
    venue: &str,
    cancel: &CancelToken,
) -> Result<i64, String> {
    let adapter = provider
        .adapter(venue)
        .ok_or_else(|| format!("Venue {venue} adapter is not available."))?;
    let client = HttpClient::new();
    let send_ms = local_unix_ms();
    let server_ms = adapter
        .fetch_server_time(&client, cancel)
        .map_err(|error| error.message().to_owned())?;
    let receive_ms = local_unix_ms();
    // Compensate for half the request round trip (the server samples between send and receive).
    let midpoint = send_ms.saturating_add(receive_ms.saturating_sub(send_ms) / 2);
    Ok(server_ms.saturating_sub(midpoint))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochart_core::Timeframe::{D1, H1, H4, M1, M5, M15, M30, W1};

    const NOW: i64 = 1_767_225_600_000 + 14 * 3_600_000 + 32 * 60_000 + 5_000; // Thu 2026-01-01 14:32:05 UTC

    #[test]
    fn countdown_matches_every_timeframe_bucket() {
        assert_eq!(countdown_remaining_ms(M1, NOW, None), Some(55_000));
        assert_eq!(countdown_remaining_ms(M5, NOW, None), Some(175_000));
        assert_eq!(countdown_remaining_ms(M15, NOW, None), Some(775_000));
        assert_eq!(countdown_remaining_ms(M30, NOW, None), Some(1_675_000));
        assert_eq!(countdown_remaining_ms(H1, NOW, None), Some(1_675_000));
        assert_eq!(countdown_remaining_ms(H4, NOW, None), Some(5_275_000));
        assert_eq!(countdown_remaining_ms(D1, NOW, None), Some(34_075_000));
        // Weekly bucket starts Thursday 2026-01-01 00:00 UTC.
        assert_eq!(
            countdown_remaining_ms(W1, NOW, None),
            Some(6 * 86_400_000 + 34_075_000)
        );
        // One millisecond before the minute closes, then rollover.
        assert_eq!(countdown_remaining_ms(M1, NOW + 54_999, None), Some(1));
        assert_eq!(countdown_remaining_ms(M1, NOW + 55_000, None), Some(60_000));
        // Milliseconds before the weekly close and rollover.
        let week_close = 1_767_225_600_000 + 7 * 86_400_000;
        assert_eq!(countdown_remaining_ms(W1, week_close - 1, None), Some(1));
        assert_eq!(
            countdown_remaining_ms(W1, week_close, None),
            Some(7 * 86_400_000)
        );
    }

    #[test]
    fn countdown_prefers_the_forming_bar_bucket_and_falls_back_when_stale() {
        let open = 1_767_225_600_000 + 14 * 3_600_000 + 32 * 60_000; // 14:32:00
        assert_eq!(countdown_remaining_ms(M1, NOW, Some(open)), Some(55_000));
        // Venue opened the next candle slightly before the estimated clock rolled over: the
        // forming bar's bucket close wins (remaining may exceed one timeframe by the skew).
        assert_eq!(
            countdown_remaining_ms(M1, NOW, Some(open + 60_000)),
            Some(115_000)
        );
        // A forming bar more than one timeframe ahead is ignored.
        assert_eq!(
            countdown_remaining_ms(M1, NOW, Some(open + 120_000)),
            Some(55_000)
        );
        // A stale forming bar (previous bucket, already closed) falls back to the clock bucket.
        assert_eq!(
            countdown_remaining_ms(M1, NOW, Some(open - 60_000)),
            Some(55_000)
        );
        // A forming bar far in the future is ignored.
        assert_eq!(
            countdown_remaining_ms(M1, NOW, Some(open + 600_000)),
            Some(55_000)
        );
        // Unrepresentable timestamps return None without panicking.
        assert_eq!(countdown_remaining_ms(M1, i64::MAX - 50_000, None), None);
        assert_eq!(countdown_remaining_ms(M1, i64::MIN, None), None);
        assert_eq!(countdown_remaining_ms(W1, i64::MIN + 1_000_000, None), None);
    }

    #[test]
    fn clock_state_tracks_offsets_retries_and_failures() {
        let mut state = SourceClockState::default();
        assert_eq!(state.offset_ms("BINANCE"), 0);
        assert!(!state.is_synced("BINANCE"));
        assert!(state.is_due("BINANCE", 0));
        assert!(!state.is_due("", 0));
        state.record_success("binance", 3_500, 1_000);
        assert_eq!(state.offset_ms("BINANCE"), 3_500);
        assert!(state.is_synced("BINANCE"));
        assert_eq!(state.source_now_ms("BINANCE", 1_000), 4_500);
        assert!(!state.is_due("BINANCE", 1_000 + SOURCE_CLOCK_REFRESH_MS - 1));
        assert!(state.is_due("BINANCE", 1_000 + SOURCE_CLOCK_REFRESH_MS));
        // A failure keeps the last offset and schedules a retry after the retry interval.
        state.record_failure("BINANCE", String::from("timeout"), 70_000);
        assert_eq!(state.offset_ms("BINANCE"), 3_500);
        assert!(state.is_synced("BINANCE"));
        let clock = state.venue_clock("BINANCE").expect("clock");
        assert_eq!(clock.last_error.as_deref(), Some("timeout"));
        assert_eq!(clock.last_success_ms, Some(1_000));
        assert!(!state.is_due("BINANCE", 70_000 + SOURCE_CLOCK_RETRY_MS - 1));
        assert!(state.is_due("BINANCE", 70_000 + SOURCE_CLOCK_RETRY_MS));
        // A never-synced venue stays on the local clock (offset 0) and retries after failures.
        state.record_failure("OKX", String::from("offline"), 5_000);
        assert_eq!(state.offset_ms("OKX"), 0);
        assert!(!state.is_synced("OKX"));
        assert!(!state.is_due("OKX", 5_000 + SOURCE_CLOCK_RETRY_MS - 1));
        assert!(state.is_due("OKX", 5_000 + SOURCE_CLOCK_RETRY_MS));
        // A later success replaces the offset and clears the error.
        state.record_success("OKX", -250, 20_000);
        assert_eq!(state.offset_ms("OKX"), -250);
        assert!(state.is_synced("OKX"));
        assert_eq!(
            state
                .venue_clock("OKX")
                .and_then(|c| c.last_error.as_deref()),
            None
        );
        // Empty venue names are ignored.
        state.record_success("  ", 99, 1);
        state.record_failure("  ", String::from("x"), 1);
        assert_eq!(state.venue_clock(""), None);
    }
}
