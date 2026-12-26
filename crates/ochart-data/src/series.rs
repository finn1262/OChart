//! Revisioned in-memory series cache with strict closed/forming invariants.
//!
//! A [`SeriesStore`] owns one bounded, revisioned state per [`SeriesKey`]:
//!
//! - Closed history is always sorted strictly ascending by open time with unique timestamps.
//! - A forming bar is provisional and never enters closed history. A closed bar whose timestamp
//!   equals the forming bar's timestamp replaces it exactly once and clears it.
//! - Re-applying an identical closed or forming update is idempotent: the state and its revision
//!   do not change.
//! - Closed bars that would rewrite existing history or arrive older than the newest closed bar
//!   are rejected explicitly instead of being silently ignored.
//! - Each series retains at most a configurable number of closed bars; older bars are evicted
//!   from the front when the cap is reached.

use std::collections::VecDeque;

use ochart_core::{BarUpdate, ClosedBar, FormingBar, SeriesKey, Timeframe};

use crate::normalize::normalize_closed_bars;

/// Default maximum number of closed bars retained per series (one million).
pub const DEFAULT_MAX_BARS_PER_SERIES: usize = 1_000_000;

/// Error returned when a series store cannot be constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeriesStoreError {
    /// The configured closed-bar limit was zero; at least one bar must be allowed.
    ZeroBarLimit,
}

impl std::fmt::Display for SeriesStoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroBarLimit => formatter.write_str("series store bar limit must be at least 1"),
        }
    }
}

impl std::error::Error for SeriesStoreError {}

/// Immutable view of one series at a specific revision.
#[derive(Debug, Clone, PartialEq)]
pub struct SeriesSnapshot {
    /// The series this snapshot describes.
    pub key: SeriesKey,
    /// Closed history in strictly ascending open-time order.
    pub bars: Vec<ClosedBar>,
    /// The provisional forming bar, when one is current.
    pub forming: Option<FormingBar>,
    /// Per-series revision; advances by at least one on every applied change.
    pub revision: u64,
}

impl SeriesSnapshot {
    /// The newest closed bar, when history is not empty.
    pub fn last_closed(&self) -> Option<&ClosedBar> {
        self.bars.last()
    }

    /// Returns whether the snapshot contains neither closed nor forming bars.
    pub fn is_empty(&self) -> bool {
        self.bars.is_empty() && self.forming.is_none()
    }

    /// The timeframe of the series.
    pub fn timeframe(&self) -> Timeframe {
        self.key.timeframe()
    }
}

/// Result of replacing a series' closed history with [`SeriesStore::insert_history`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryOutcome {
    /// Per-series revision after the call (0 when an empty history was inserted for an unknown
    /// series and no entry was created).
    pub revision: u64,
    /// Whether the stored state changed; when false the revision did not advance.
    pub changed: bool,
    /// Number of closed bars retained.
    pub bars: usize,
    /// Duplicate timestamps removed during normalization (latest occurrence kept).
    pub duplicates_removed: usize,
    /// Oldest bars dropped from the front to respect the per-series cap.
    pub truncated: usize,
    /// Whether an existing forming bar was cleared because history now covers its timestamp.
    pub forming_cleared: bool,
}

/// Details of an applied live update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppliedUpdate {
    /// Per-series revision after the update.
    pub revision: u64,
    /// True when a closed bar finalized a forming bar with the same timestamp.
    pub replaced_forming: bool,
    /// True when a forming bar older than the arriving closed bar was discarded as stale.
    pub dropped_stale_forming: bool,
    /// Number of oldest closed bars evicted to respect the per-series cap.
    pub evicted_closed: usize,
}

/// Why an update was refused by [`SeriesStore::apply_update`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    /// A closed bar arrived for a timestamp older than the newest closed bar that is not stored.
    OutOfOrderClosed,
    /// A closed bar disagreed with the already stored closed bar at the same timestamp.
    ClosedConflict,
    /// A forming bar arrived for a timestamp older than the current forming bar.
    OutOfOrderForming,
    /// A forming bar arrived for a timestamp at or before the newest closed bar.
    FormingNotAfterClosed,
}

impl std::fmt::Display for RejectReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::OutOfOrderClosed => "closed bar is older than the newest closed bar",
            Self::ClosedConflict => "closed bar conflicts with stored closed history",
            Self::OutOfOrderForming => "forming bar is older than the current forming bar",
            Self::FormingNotAfterClosed => "forming bar is not newer than the newest closed bar",
        })
    }
}

/// Outcome of applying one [`BarUpdate`] to a [`SeriesStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// The update changed the series; the revision advanced.
    Applied(AppliedUpdate),
    /// The update matched stored state exactly; nothing changed and the revision did not advance.
    Duplicate,
    /// The update was refused; the series is unchanged.
    Rejected(RejectReason),
}

#[derive(Debug, Clone)]
struct SeriesEntry {
    key: SeriesKey,
    bars: VecDeque<ClosedBar>,
    forming: Option<FormingBar>,
    revision: u64,
}

/// Revisioned, bounded in-memory cache of closed and forming series.
///
/// See the module documentation for the invariants enforced on every mutation.
#[derive(Debug, Clone)]
pub struct SeriesStore {
    max_bars_per_series: usize,
    entries: Vec<SeriesEntry>,
    revision: u64,
}

impl Default for SeriesStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SeriesStore {
    /// Creates an empty store using [`DEFAULT_MAX_BARS_PER_SERIES`].
    pub fn new() -> Self {
        Self {
            max_bars_per_series: DEFAULT_MAX_BARS_PER_SERIES,
            entries: Vec::new(),
            revision: 0,
        }
    }

    /// Creates an empty store with an explicit per-series closed-bar cap.
    ///
    /// # Errors
    ///
    /// Returns [`SeriesStoreError::ZeroBarLimit`] when `max_bars_per_series` is zero.
    pub fn with_limit(max_bars_per_series: usize) -> Result<Self, SeriesStoreError> {
        if max_bars_per_series == 0 {
            return Err(SeriesStoreError::ZeroBarLimit);
        }
        Ok(Self {
            max_bars_per_series,
            entries: Vec::new(),
            revision: 0,
        })
    }

    /// Maximum number of closed bars retained per series.
    pub const fn max_bars_per_series(&self) -> usize {
        self.max_bars_per_series
    }

    /// Store-wide revision; advances on every applied change to any series.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Number of series currently held (including series that only have a forming bar).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the store holds no series.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns whether the store holds state for `key`.
    pub fn contains_key(&self, key: &SeriesKey) -> bool {
        self.find(key).is_some()
    }

    /// Iterates over the stored series keys in first-insertion order.
    pub fn keys(&self) -> impl Iterator<Item = &SeriesKey> {
        self.entries.iter().map(|entry| &entry.key)
    }

    /// Returns the current per-series revision, or `None` for an unknown series.
    pub fn series_revision(&self, key: &SeriesKey) -> Option<u64> {
        self.find(key).map(|index| self.entries[index].revision)
    }

    /// Returns an immutable snapshot of `key`, or `None` for an unknown series.
    pub fn snapshot(&self, key: &SeriesKey) -> Option<SeriesSnapshot> {
        let index = self.find(key)?;
        let entry = &self.entries[index];
        Some(SeriesSnapshot {
            key: entry.key.clone(),
            bars: entry.bars.iter().copied().collect(),
            forming: entry.forming,
            revision: entry.revision,
        })
    }

    /// Returns the current forming bar of `key`, or `None` when the series is unknown or has
    /// no forming bar.
    ///
    /// Unlike [`SeriesStore::snapshot`] this does not clone the closed history, so live forming
    /// updates can be read back without an O(history) copy.
    pub fn forming(&self, key: &SeriesKey) -> Option<FormingBar> {
        let index = self.find(key)?;
        self.entries[index].forming
    }

    /// Removes a series and returns its last snapshot, or `None` when it was not stored.
    ///
    /// Removing an existing series advances the store-wide revision.
    pub fn remove(&mut self, key: &SeriesKey) -> Option<SeriesSnapshot> {
        let index = self.find(key)?;
        let entry = self.entries.remove(index);
        self.bump_revision();
        Some(SeriesSnapshot {
            key: entry.key,
            bars: entry.bars.into_iter().collect(),
            forming: entry.forming,
            revision: entry.revision,
        })
    }

    /// Removes every series; the store-wide revision advances when anything was removed.
    pub fn clear(&mut self) {
        if !self.entries.is_empty() {
            self.entries.clear();
            self.bump_revision();
        }
    }

    /// Replaces the closed history of `key` with normalized `bars`.
    ///
    /// Input bars are sorted by open time and duplicate timestamps keep the latest occurrence.
    /// When more than the per-series cap remain, the oldest bars are dropped. A forming bar is
    /// kept only when it is strictly newer than the newest closed bar after the insert; otherwise
    /// it is cleared because history now covers its timestamp. The revision advances only when the
    /// resulting state differs from the stored state. Inserting an empty history for an unknown
    /// series is a no-op: no series entry is created and the revision does not advance.
    pub fn insert_history(&mut self, key: SeriesKey, bars: Vec<ClosedBar>) -> HistoryOutcome {
        let normalized = normalize_closed_bars(bars);
        let duplicates_removed = normalized.report().duplicates_removed();
        let mut bars = normalized.into_bars();
        let truncated = bars.len().saturating_sub(self.max_bars_per_series);
        if truncated > 0 {
            bars.drain(..truncated);
        }
        let last_time = bars.last().map(ClosedBar::time);
        let Some(index) = self.find(&key) else {
            if bars.is_empty() {
                return HistoryOutcome {
                    revision: 0,
                    changed: false,
                    bars: 0,
                    duplicates_removed,
                    truncated: 0,
                    forming_cleared: false,
                };
            }
            let revision = self.bump_revision();
            let bar_count = bars.len();
            self.entries.push(SeriesEntry {
                key,
                bars: bars.into_iter().collect(),
                forming: None,
                revision,
            });
            return HistoryOutcome {
                revision,
                changed: true,
                bars: bar_count,
                duplicates_removed,
                truncated,
                forming_cleared: false,
            };
        };
        let entry = &mut self.entries[index];
        let mut changed = entry.bars.len() != bars.len()
            || entry.bars.iter().zip(bars.iter()).any(|(a, b)| a != b);
        let forming_cleared = match (entry.forming, last_time) {
            (Some(forming), Some(last)) if forming.time() <= last => {
                entry.forming = None;
                changed = true;
                true
            }
            _ => false,
        };
        if changed {
            entry.bars = bars.into_iter().collect();
            let revision = self.bump_revision();
            let entry = &mut self.entries[index];
            entry.revision = revision;
        }
        let entry = &self.entries[index];
        HistoryOutcome {
            revision: entry.revision,
            changed,
            bars: entry.bars.len(),
            duplicates_removed,
            truncated,
            forming_cleared,
        }
    }

    /// Applies a live bar update and enforces the closed/forming invariants.
    ///
    /// Forming updates never enter closed history. A closed bar whose timestamp equals the
    /// current forming bar finalizes it: the forming bar is cleared and the closed bar is appended
    /// exactly once. Repeating an identical update returns [`ApplyOutcome::Duplicate`] without
    /// advancing the revision. Conflicting or out-of-order updates return
    /// [`ApplyOutcome::Rejected`] and leave the series untouched.
    pub fn apply_update(&mut self, update: &BarUpdate) -> ApplyOutcome {
        match update {
            BarUpdate::Forming(key, bar) => self.apply_forming(key, *bar),
            BarUpdate::Closed(key, bar) => self.apply_closed(key, *bar),
        }
    }

    fn apply_forming(&mut self, key: &SeriesKey, bar: FormingBar) -> ApplyOutcome {
        let Some(index) = self.find(key) else {
            let revision = self.bump_revision();
            self.entries.push(SeriesEntry {
                key: key.clone(),
                bars: VecDeque::new(),
                forming: Some(bar),
                revision,
            });
            return ApplyOutcome::Applied(AppliedUpdate {
                revision,
                replaced_forming: false,
                dropped_stale_forming: false,
                evicted_closed: 0,
            });
        };
        let entry = &self.entries[index];
        if let Some(last) = entry.bars.back()
            && bar.time() <= last.time()
        {
            return ApplyOutcome::Rejected(RejectReason::FormingNotAfterClosed);
        }
        if let Some(current) = entry.forming {
            if bar.time() < current.time() {
                return ApplyOutcome::Rejected(RejectReason::OutOfOrderForming);
            }
            if bar == current {
                return ApplyOutcome::Duplicate;
            }
        }
        let revision = self.bump_revision();
        let entry = &mut self.entries[index];
        entry.forming = Some(bar);
        entry.revision = revision;
        ApplyOutcome::Applied(AppliedUpdate {
            revision,
            replaced_forming: false,
            dropped_stale_forming: false,
            evicted_closed: 0,
        })
    }

    fn apply_closed(&mut self, key: &SeriesKey, bar: ClosedBar) -> ApplyOutcome {
        if let Some(index) = self.find(key) {
            let entry = &self.entries[index];
            if let Some(last) = entry.bars.back() {
                if bar.time() < last.time() {
                    return match entry
                        .bars
                        .binary_search_by_key(&bar.time(), ClosedBar::time)
                    {
                        Ok(position) if entry.bars[position] == bar => ApplyOutcome::Duplicate,
                        Ok(_) => ApplyOutcome::Rejected(RejectReason::ClosedConflict),
                        Err(_) => ApplyOutcome::Rejected(RejectReason::OutOfOrderClosed),
                    };
                }
                if bar.time() == last.time() {
                    return if *last == bar {
                        ApplyOutcome::Duplicate
                    } else {
                        ApplyOutcome::Rejected(RejectReason::ClosedConflict)
                    };
                }
            }
            let entry = &mut self.entries[index];
            let mut replaced_forming = false;
            let mut dropped_stale_forming = false;
            if let Some(forming) = entry.forming {
                if forming.time() == bar.time() {
                    replaced_forming = true;
                    entry.forming = None;
                } else if forming.time() < bar.time() {
                    dropped_stale_forming = true;
                    entry.forming = None;
                }
            }
            let evicted_closed = if entry.bars.len() >= self.max_bars_per_series {
                entry.bars.pop_front();
                1
            } else {
                0
            };
            entry.bars.push_back(bar);
            let revision = self.bump_revision();
            let entry = &mut self.entries[index];
            entry.revision = revision;
            return ApplyOutcome::Applied(AppliedUpdate {
                revision,
                replaced_forming,
                dropped_stale_forming,
                evicted_closed,
            });
        }
        let revision = self.bump_revision();
        let mut bars = VecDeque::new();
        bars.push_back(bar);
        self.entries.push(SeriesEntry {
            key: key.clone(),
            bars,
            forming: None,
            revision,
        });
        ApplyOutcome::Applied(AppliedUpdate {
            revision,
            replaced_forming: false,
            dropped_stale_forming: false,
            evicted_closed: 0,
        })
    }

    fn find(&self, key: &SeriesKey) -> Option<usize> {
        self.entries.iter().position(|entry| &entry.key == key)
    }

    fn bump_revision(&mut self) -> u64 {
        self.revision += 1;
        self.revision
    }
}

#[cfg(test)]
mod tests {
    use ochart_core::{BarError, Timeframe};

    use super::*;

    fn key() -> SeriesKey {
        SeriesKey::new("TEST", "BTCUSD", Timeframe::M1).expect("valid key")
    }

    fn closed(minute: i64, close: f64) -> ClosedBar {
        ClosedBar::new(
            minute * 60_000,
            close - 0.5,
            close + 1.0,
            close - 1.0,
            close,
            10.0 + minute.unsigned_abs() as f64,
        )
        .expect("valid bar")
    }

    fn forming(minute: i64, close: f64) -> FormingBar {
        FormingBar::new(minute * 60_000, close, close + 0.5, close - 0.5, close, 1.0)
            .expect("valid forming bar")
    }

    fn closed_update(minute: i64, close: f64) -> BarUpdate {
        BarUpdate::Closed(key(), closed(minute, close))
    }

    fn forming_update(minute: i64, close: f64) -> BarUpdate {
        BarUpdate::Forming(key(), forming(minute, close))
    }

    fn applied(outcome: ApplyOutcome) -> AppliedUpdate {
        match outcome {
            ApplyOutcome::Applied(update) => update,
            other => panic!("expected applied update, got {other:?}"),
        }
    }

    #[test]
    fn zero_limit_is_rejected() {
        assert_eq!(
            SeriesStore::with_limit(0).expect_err("zero limit"),
            SeriesStoreError::ZeroBarLimit
        );
    }

    #[test]
    fn forming_updates_never_enter_closed_history() {
        let mut store = SeriesStore::new();
        let outcome = store.apply_update(&forming_update(0, 100.0));
        assert!(!applied(outcome).replaced_forming);
        let snapshot = store.snapshot(&key()).expect("snapshot");
        assert!(snapshot.bars.is_empty());
        assert_eq!(snapshot.forming, Some(forming(0, 100.0)));
        assert_eq!(snapshot.revision, 1);

        // A forming revision replaces the previous forming bar.
        let outcome = applied(store.apply_update(&forming_update(0, 101.0)));
        assert_eq!(outcome.revision, 2);
        let snapshot = store.snapshot(&key()).expect("snapshot");
        assert!(snapshot.bars.is_empty());
        assert_eq!(snapshot.forming, Some(forming(0, 101.0)));

        // Repeating the same forming bar is idempotent.
        assert_eq!(
            store.apply_update(&forming_update(0, 101.0)),
            ApplyOutcome::Duplicate
        );
        assert_eq!(store.revision(), 2);
    }

    #[test]
    fn forming_accessor_reads_current_forming_bar() {
        let mut store = SeriesStore::new();
        assert_eq!(store.forming(&key()), None);
        store.apply_update(&forming_update(0, 100.0));
        assert_eq!(store.forming(&key()), Some(forming(0, 100.0)));
        store.apply_update(&forming_update(0, 102.0));
        assert_eq!(store.forming(&key()), Some(forming(0, 102.0)));
        // Finalizing the bucket clears the forming bar; the closed history stays snapshot-only.
        store.apply_update(&closed_update(0, 103.0));
        assert_eq!(store.forming(&key()), None);
        assert_eq!(store.snapshot(&key()).expect("snapshot").bars.len(), 1);
        // Unknown keys return None.
        assert_eq!(
            store.forming(&SeriesKey::new("BYBIT", "ETHUSDT", Timeframe::M1).expect("key")),
            None
        );
    }

    #[test]
    fn closed_bar_replaces_forming_exactly_once() {
        let mut store = SeriesStore::new();
        store.apply_update(&forming_update(0, 100.0));
        store.apply_update(&forming_update(0, 102.0));

        let outcome = applied(store.apply_update(&closed_update(0, 103.0)));
        assert!(outcome.replaced_forming);
        assert!(!outcome.dropped_stale_forming);
        let snapshot = store.snapshot(&key()).expect("snapshot");
        assert_eq!(snapshot.bars, vec![closed(0, 103.0)]);
        assert!(snapshot.forming.is_none());
        assert_eq!(snapshot.revision, 3);

        // Duplicate close is idempotent and never appends twice.
        assert_eq!(
            store.apply_update(&closed_update(0, 103.0)),
            ApplyOutcome::Duplicate
        );
        assert_eq!(store.snapshot(&key()).expect("snapshot").bars.len(), 1);
        assert_eq!(store.revision(), 3);

        // A late forming bar for the finalized timestamp is refused.
        assert_eq!(
            store.apply_update(&forming_update(0, 104.0)),
            ApplyOutcome::Rejected(RejectReason::FormingNotAfterClosed)
        );
    }

    #[test]
    fn conflicting_closed_bar_is_rejected_not_rewritten() {
        let mut store = SeriesStore::new();
        store.apply_update(&closed_update(0, 100.0));
        store.apply_update(&closed_update(1, 101.0));
        assert_eq!(
            store.apply_update(&closed_update(1, 999.0)),
            ApplyOutcome::Rejected(RejectReason::ClosedConflict)
        );
        assert_eq!(
            store.apply_update(&closed_update(0, 999.0)),
            ApplyOutcome::Rejected(RejectReason::ClosedConflict)
        );
        let snapshot = store.snapshot(&key()).expect("snapshot");
        assert_eq!(snapshot.bars, vec![closed(0, 100.0), closed(1, 101.0)]);
        assert_eq!(store.revision(), 2);
    }

    #[test]
    fn out_of_order_and_missing_old_closed_bars_are_rejected() {
        let mut store = SeriesStore::new();
        store.apply_update(&closed_update(5, 100.0));
        assert_eq!(
            store.apply_update(&closed_update(3, 99.0)),
            ApplyOutcome::Rejected(RejectReason::OutOfOrderClosed)
        );
        // An older duplicate of stored history is still idempotent.
        assert_eq!(
            store.apply_update(&closed_update(5, 100.0)),
            ApplyOutcome::Duplicate
        );
        assert_eq!(store.revision(), 1);
    }

    #[test]
    fn out_of_order_forming_is_rejected() {
        let mut store = SeriesStore::new();
        store.apply_update(&closed_update(0, 100.0));
        store.apply_update(&forming_update(2, 101.0));
        assert_eq!(
            store.apply_update(&forming_update(1, 100.5)),
            ApplyOutcome::Rejected(RejectReason::OutOfOrderForming)
        );
        assert_eq!(
            store.snapshot(&key()).expect("snapshot").forming,
            Some(forming(2, 101.0))
        );
    }

    #[test]
    fn closed_bar_ahead_of_forming_drops_the_stale_forming_bar() {
        let mut store = SeriesStore::new();
        store.apply_update(&closed_update(0, 100.0));
        store.apply_update(&forming_update(1, 101.0));
        let outcome = applied(store.apply_update(&closed_update(2, 102.0)));
        assert!(!outcome.replaced_forming);
        assert!(outcome.dropped_stale_forming);
        let snapshot = store.snapshot(&key()).expect("snapshot");
        assert_eq!(snapshot.bars, vec![closed(0, 100.0), closed(2, 102.0)]);
        assert!(snapshot.forming.is_none());
    }

    #[test]
    fn closed_bar_before_a_newer_forming_bar_keeps_the_forming_bar() {
        let mut store = SeriesStore::new();
        store.apply_update(&closed_update(0, 100.0));
        store.apply_update(&forming_update(2, 102.0));
        let outcome = applied(store.apply_update(&closed_update(1, 101.0)));
        assert!(!outcome.replaced_forming);
        assert!(!outcome.dropped_stale_forming);
        let snapshot = store.snapshot(&key()).expect("snapshot");
        assert_eq!(snapshot.bars, vec![closed(0, 100.0), closed(1, 101.0)]);
        assert_eq!(snapshot.forming, Some(forming(2, 102.0)));
    }

    #[test]
    fn bar_cap_evicts_oldest_closed_bars_and_reports_evictions() {
        let mut store = SeriesStore::with_limit(3).expect("valid limit");
        for minute in 0..3 {
            let update = applied(store.apply_update(&closed_update(minute, 100.0 + minute as f64)));
            assert_eq!(update.evicted_closed, 0);
        }
        let update = applied(store.apply_update(&closed_update(3, 103.0)));
        assert_eq!(update.evicted_closed, 1);
        let snapshot = store.snapshot(&key()).expect("snapshot");
        let times: Vec<i64> = snapshot.bars.iter().map(ClosedBar::time).collect();
        assert_eq!(times, vec![60_000, 120_000, 180_000]);
    }

    #[test]
    fn insert_history_normalizes_dedupes_and_truncates() {
        let mut store = SeriesStore::with_limit(3).expect("valid limit");
        let bars = vec![
            closed(4, 104.0),
            closed(0, 100.0),
            closed(2, 102.0),
            closed(1, 101.0),
            closed(2, 202.0),
            closed(3, 103.0),
        ];
        let outcome = store.insert_history(key(), bars);
        assert!(outcome.changed);
        assert_eq!(outcome.bars, 3);
        assert_eq!(outcome.duplicates_removed, 1);
        assert_eq!(outcome.truncated, 2);
        assert_eq!(outcome.revision, 1);
        let snapshot = store.snapshot(&key()).expect("snapshot");
        let times: Vec<i64> = snapshot.bars.iter().map(ClosedBar::time).collect();
        assert_eq!(times, vec![2 * 60_000, 3 * 60_000, 4 * 60_000]);
        assert_eq!(snapshot.bars[0].close(), 202.0);

        // Inserting the same history again changes nothing.
        let again = store.insert_history(
            key(),
            vec![closed(2, 202.0), closed(3, 103.0), closed(4, 104.0)],
        );
        assert!(!again.changed);
        assert_eq!(again.revision, 1);
        assert_eq!(store.revision(), 1);
    }

    #[test]
    fn insert_history_empty_on_unknown_key_does_not_create_a_series() {
        let mut store = SeriesStore::new();
        let outcome = store.insert_history(key(), Vec::new());
        assert!(!outcome.changed);
        assert_eq!(outcome.revision, 0);
        assert_eq!(outcome.bars, 0);
        assert_eq!(outcome.truncated, 0);
        assert!(!outcome.forming_cleared);
        assert_eq!(store.revision(), 0);
        assert!(store.is_empty());
        assert_eq!(store.len(), 0);
        assert_eq!(store.keys().count(), 0);
        assert!(!store.contains_key(&key()));
        assert!(store.snapshot(&key()).is_none());

        // The first non-empty history creates the series at the first revision.
        let outcome = store.insert_history(key(), vec![closed(0, 100.0)]);
        assert!(outcome.changed);
        assert_eq!(outcome.revision, 1);
        assert_eq!(outcome.bars, 1);
        assert_eq!(store.revision(), 1);
        assert_eq!(store.len(), 1);
        assert_eq!(store.keys().count(), 1);
        assert_eq!(store.series_revision(&key()), Some(1));

        // Clearing an existing series with an empty history still advances the revision.
        let outcome = store.insert_history(key(), Vec::new());
        assert!(outcome.changed);
        assert_eq!(outcome.revision, 2);
        assert_eq!(outcome.bars, 0);
        assert_eq!(store.snapshot(&key()).expect("snapshot").bars.len(), 0);
        assert_eq!(store.revision(), 2);
    }

    #[test]
    fn insert_history_clears_forming_only_when_covered() {
        let mut store = SeriesStore::new();
        store.apply_update(&forming_update(5, 105.0));

        // History ends before the forming bar: the forming bar stays current.
        let outcome = store.insert_history(key(), vec![closed(0, 100.0), closed(1, 101.0)]);
        assert!(!outcome.forming_cleared);
        assert_eq!(
            store.snapshot(&key()).expect("snapshot").forming,
            Some(forming(5, 105.0))
        );

        // History reaches the forming timestamp: the forming bar is cleared.
        let outcome = store.insert_history(key(), vec![closed(0, 100.0), closed(5, 105.0)]);
        assert!(outcome.forming_cleared);
        let snapshot = store.snapshot(&key()).expect("snapshot");
        assert!(snapshot.forming.is_none());
        assert_eq!(snapshot.bars.len(), 2);
    }

    #[test]
    fn remove_and_clear_advance_store_revision() {
        let mut store = SeriesStore::new();
        assert!(store.is_empty());
        store.apply_update(&closed_update(0, 100.0));
        assert!(store.contains_key(&key()));
        assert_eq!(store.series_revision(&key()), Some(1));
        let removed = store.remove(&key()).expect("removed");
        assert_eq!(removed.bars.len(), 1);
        assert!(store.is_empty());
        assert_eq!(store.revision(), 2);
        assert!(store.remove(&key()).is_none());
        assert_eq!(store.revision(), 2);

        store.insert_history(key(), vec![closed(0, 100.0)]);
        let before = store.revision();
        store.clear();
        assert_eq!(store.revision(), before + 1);
        store.clear();
        assert_eq!(store.revision(), before + 1);
    }

    #[test]
    fn snapshots_are_independent_of_later_updates() {
        let mut store = SeriesStore::new();
        store.apply_update(&closed_update(0, 100.0));
        let snapshot = store.snapshot(&key()).expect("snapshot");
        store.apply_update(&closed_update(1, 101.0));
        assert_eq!(snapshot.bars.len(), 1);
        assert_eq!(snapshot.revision, 1);
        assert_eq!(store.snapshot(&key()).expect("snapshot").bars.len(), 2);
        assert!(
            store
                .snapshot(&SeriesKey::new("OTHER", "ETHUSD", Timeframe::M1).expect("key"))
                .is_none()
        );
    }

    #[test]
    fn multiple_series_are_independent() {
        let mut store = SeriesStore::new();
        let other = SeriesKey::new("TEST", "ETHUSD", Timeframe::M1).expect("key");
        store.apply_update(&closed_update(0, 100.0));
        store.apply_update(&BarUpdate::Closed(other.clone(), closed(0, 200.0)));
        assert_eq!(store.len(), 2);
        assert_eq!(
            store.snapshot(&key()).expect("snapshot").bars[0].close(),
            100.0
        );
        assert_eq!(
            store.snapshot(&other).expect("snapshot").bars[0].close(),
            200.0
        );
        let keys: Vec<&SeriesKey> = store.keys().collect();
        assert_eq!(keys, vec![&key(), &other]);
        assert!(store.series_revision(&other).is_some());
    }

    /// Deterministic xorshift PRNG for the model-based test.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, bound: u64) -> u64 {
            self.next() % bound
        }
    }

    #[test]
    fn randomized_updates_match_a_reference_model() {
        let mut rng = Rng(0x5eed_1234_abcd_ef01);
        let mut store = SeriesStore::with_limit(64).expect("limit");
        let mut model: Vec<ClosedBar> = Vec::new();
        let mut model_forming: Option<FormingBar> = None;
        let mut last_minute: i64 = 0;

        for step in 0..2000 {
            let roll = rng.below(100);
            let close = 100.0 + (rng.below(500) as f64) * 0.1;
            if roll < 30 {
                // Advance the clock with a new closed bar.
                last_minute += 1;
                let bar = closed(last_minute, close);
                let outcome = applied(store.apply_update(&BarUpdate::Closed(key(), bar)));
                model.push(bar);
                if model.len() > 64 {
                    model.remove(0);
                }
                if let Some(forming) = model_forming
                    && forming.time() <= bar.time()
                {
                    model_forming = None;
                    if forming.time() == bar.time() {
                        assert!(outcome.replaced_forming);
                    } else {
                        assert!(outcome.dropped_stale_forming);
                    }
                }
            } else if roll < 55 {
                // New or revised forming bar for the current minute.
                let minute = last_minute + 1;
                let bar = forming(minute, close);
                let _ = store.apply_update(&BarUpdate::Forming(key(), bar));
                model_forming = Some(bar);
            } else if roll < 70 && last_minute > 0 {
                // Duplicate of the newest closed bar.
                let duplicate = *model.last().expect("non-empty model");
                assert_eq!(
                    store.apply_update(&BarUpdate::Closed(key(), duplicate)),
                    ApplyOutcome::Duplicate
                );
            } else if roll < 80 && last_minute > 0 {
                // Conflicting or out-of-order closed bar must be rejected. The 900+ price band
                // never collides with the 100..150 band used by legitimate bars.
                let older_minute = last_minute - rng.below(3) as i64;
                let candidate = closed(older_minute, 900.0 + (rng.below(500) as f64) * 0.1);
                let outcome = store.apply_update(&BarUpdate::Closed(key(), candidate));
                assert!(
                    matches!(outcome, ApplyOutcome::Rejected(_)),
                    "step {step}: {outcome:?}"
                );
            } else if roll < 90 {
                // Stale forming bar at or before the newest closed bar.
                if last_minute > 0 {
                    let stale = forming(last_minute - rng.below(2) as i64, close);
                    assert_eq!(
                        store.apply_update(&BarUpdate::Forming(key(), stale)),
                        ApplyOutcome::Rejected(RejectReason::FormingNotAfterClosed)
                    );
                }
            } else {
                // History replacement.
                let start = last_minute.saturating_sub(20);
                let replacement: Vec<ClosedBar> = (start..=last_minute)
                    .map(|minute| closed(minute, 50.0 + minute as f64))
                    .collect();
                let outcome = store.insert_history(key(), replacement.clone());
                model = replacement;
                if model.len() > 64 {
                    let drop = model.len() - 64;
                    model.drain(..drop);
                }
                let last = model.last().map(ClosedBar::time).unwrap_or(i64::MIN);
                if let Some(forming) = model_forming
                    && forming.time() <= last
                {
                    model_forming = None;
                    assert!(outcome.forming_cleared);
                }
            }
            match store.snapshot(&key()) {
                Some(snapshot) => {
                    assert_eq!(snapshot.bars, model, "closed bars diverged at step {step}");
                    assert_eq!(
                        snapshot.forming, model_forming,
                        "forming diverged at step {step}"
                    );
                }
                None => {
                    assert!(model.is_empty(), "store lost series at step {step}");
                    assert!(model_forming.is_none(), "store lost forming at step {step}");
                }
            }
        }
    }

    #[test]
    fn closed_bar_errors_remain_comparable_in_snapshots() {
        // Guards that the rejected-error vocabulary stays usable in tests and reports.
        let error = ClosedBar::new(0, 1.0, 1.0, 1.0, 1.0, -1.0).expect_err("negative volume");
        assert_eq!(error, BarError::NegativeVolume);
    }
}
