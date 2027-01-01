//! Deterministic N-trade tick bars built from validated raw trades.
//!
//! A bar closes after exactly `n` trades: open = first trade price, high/low = extreme prices,
//! close = last trade price, volume = sum of quantities, and the bar open time is the first
//! trade time. While fewer than `n` trades are present the bar is a provisional
//! [`FormingBar`]. Trades are processed in ascending time order within each batch (so
//! newest-first venue snapshots are handled deterministically); duplicate trades are dropped when
//! either their venue id was already seen or their canonical `(time, price, quantity, side)`
//! fingerprint matches an already-seen trade from a different id namespace or without an id
//! (so feeds whose REST backfill and live stream use different id namespaces - for example
//! Binance aggregate-trade ids vs live trade ids - still deduplicate overlapping fills).
//! Distinct trades with unique ids in the same namespace or opaque venue ids are never collapsed
//! by fingerprint, even when several real fills share one millisecond and identical price/size.
//! Trades older than the open forming bar, or older than the last closed bar when no forming bar
//! is open, are dropped and counted as late rather than rewriting closed history.
//!
//! Because [`ClosedBar`] timestamps must be strictly ascending and unique, a bar whose first
//! trade shares the exact millisecond of the previous bar's open time (possible for 1-trade
//! bars or bursts) has its stored open time nudged forward by one millisecond; the original
//! first trade time is still reported by the history summary.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;

use ochart_core::{
    ClosedBar, FormingBar, MAX_TICKS_PER_BAR, MIN_TICKS_PER_BAR, Time, Trade, TradeSide,
};

/// Maximum number of recent trade ids/fingerprints kept for duplicate detection.
pub const TICK_DEDUPE_MEMORY: usize = 8192;

/// Error returned when tick bars cannot be constructed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TickBuildError {
    /// The requested bar size is outside `1..=1_000_000` trades.
    InvalidTickCount(u32),
    /// A bar could not be built from the accumulated trades (for example volume overflow).
    InvalidBar(String),
}

impl fmt::Display for TickBuildError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTickCount(count) => write!(
                formatter,
                "tick bar size must be between {MIN_TICKS_PER_BAR} and {MAX_TICKS_PER_BAR} trades (got {count})"
            ),
            Self::InvalidBar(reason) => write!(formatter, "invalid tick bar: {reason}"),
        }
    }
}

impl std::error::Error for TickBuildError {}

/// Summary of a tick-bar backfill built from raw trades.
#[derive(Debug, Clone, PartialEq)]
pub struct TickHistory {
    /// Closed tick bars in ascending open-time order.
    pub closed: Vec<ClosedBar>,
    /// Provisional forming bar when the trade count is not a multiple of `n`.
    pub forming: Option<FormingBar>,
    /// Number of trades accumulated in the forming bar (0 when there is none).
    pub forming_trades: u32,
    /// Timestamp of the first trade consumed (actual first trade time, never nudged).
    pub first_trade_time: Option<Time>,
    /// Timestamp of the last trade consumed.
    pub last_trade_time: Option<Time>,
    /// Number of unique trades consumed.
    pub trades: usize,
    /// Duplicate trades skipped (matching id or identical fingerprint).
    pub duplicates: usize,
}

/// Delta emitted by applying one batch of live or backfilled trades to a [`TickBarBuilder`].
#[derive(Debug, Clone, PartialEq)]
pub struct TickUpdate {
    /// Closed tick bars completed by this batch, in ascending order.
    pub closed: Vec<ClosedBar>,
    /// Provisional forming bar after the batch (`None` when no partial bar is open).
    pub forming: Option<FormingBar>,
    /// Number of trades accumulated in the open forming bar after the batch.
    pub forming_trades: u32,
    /// Trades accepted by the builder in this batch.
    pub accepted: usize,
    /// Duplicate trades skipped in this batch.
    pub duplicates: usize,
    /// Trades dropped because they were older than the open forming bar (or than the last
    /// completed bar boundary) and could not be applied without rewriting closed history.
    pub late_dropped: usize,
    /// First accepted trade time since the builder started.
    pub first_trade_time: Option<Time>,
    /// Most recent accepted trade time.
    pub last_trade_time: Option<Time>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TradeFingerprint {
    time: Time,
    price_bits: u64,
    quantity_bits: u64,
    side: u8,
}

impl TradeFingerprint {
    fn of(trade: &Trade) -> Self {
        let side = match trade.side() {
            Some(TradeSide::Buy) => 1,
            Some(TradeSide::Sell) => 2,
            None => 0,
        };
        Self {
            time: trade.time(),
            price_bits: trade.price().to_bits(),
            quantity_bits: trade.quantity().to_bits(),
            side,
        }
    }
}

/// Id namespace used to distinguish cross-namespace overlap from distinct same-ms fills.
#[derive(Debug, Clone, PartialEq, Eq)]
enum IdNamespace {
    /// Prefixed id such as Binance `"a:123"` or `"t:123"`; same-prefix ids are unique fills.
    Prefixed(String),
    /// Opaque venue id without a namespace prefix; authoritative and unique on its own.
    Opaque,
    /// No venue id; rely on the canonical fingerprint.
    Absent,
}

fn id_namespace(id: Option<&str>) -> IdNamespace {
    match id {
        Some(id) => match id.split_once(':') {
            Some((prefix, _)) if !prefix.is_empty() => IdNamespace::Prefixed(prefix.to_owned()),
            _ => IdNamespace::Opaque,
        },
        None => IdNamespace::Absent,
    }
}

/// True when `observed` is a duplicate of `recorded` under the fingerprint fallback.
///
/// Fingerprint dedupe applies to cross-namespace overlap (`"t:7"` vs `"a:7"`) and to
/// id-less trades. Same-namespace prefixed ids and opaque venue ids are distinct fills even
/// when they share a millisecond and identical price/quantity/side.
fn fingerprint_is_duplicate(recorded: &Option<String>, observed: &IdNamespace) -> bool {
    match observed {
        IdNamespace::Opaque => false,
        IdNamespace::Absent => true,
        IdNamespace::Prefixed(prefix) => match recorded {
            Some(other) => other != prefix,
            None => true,
        },
    }
}

/// Bounded duplicate detector shared by tick and range bar builders.
#[derive(Default)]
pub(crate) struct TradeDedupe {
    seen_ids: VecDeque<String>,
    seen_id_set: HashSet<String>,
    seen_fingerprints: VecDeque<(TradeFingerprint, Option<String>)>,
    seen_fingerprint_namespace: HashMap<TradeFingerprint, Option<String>>,
}

impl TradeDedupe {
    /// True when the venue id was already recorded, or the canonical fingerprint matches a
    /// trade from a different id namespace / without an id.
    pub(crate) fn is_duplicate(&self, trade: &Trade) -> bool {
        if trade.id().is_some_and(|id| self.seen_id_set.contains(id)) {
            return true;
        }
        let observed = id_namespace(trade.id());
        if observed == IdNamespace::Opaque {
            return false;
        }
        self.seen_fingerprint_namespace
            .get(&TradeFingerprint::of(trade))
            .is_some_and(|recorded| fingerprint_is_duplicate(recorded, &observed))
    }

    /// Records an accepted trade, evicting the oldest entries past [`TICK_DEDUPE_MEMORY`].
    pub(crate) fn record(&mut self, trade: &Trade) {
        if let Some(id) = trade.id() {
            self.seen_ids.push_back(id.to_owned());
            self.seen_id_set.insert(id.to_owned());
            if self.seen_ids.len() > TICK_DEDUPE_MEMORY
                && let Some(oldest) = self.seen_ids.pop_front()
            {
                self.seen_id_set.remove(&oldest);
            }
        }
        let namespace = match id_namespace(trade.id()) {
            IdNamespace::Prefixed(prefix) => Some(prefix),
            IdNamespace::Absent => None,
            IdNamespace::Opaque => return,
        };
        let fingerprint = TradeFingerprint::of(trade);
        // Keep exactly one eviction entry per fingerprint: accepted trades in the same
        // namespace never change the recorded namespace, so duplicate queue entries would
        // evict the map while a newer copy is still live in the window.
        if self
            .seen_fingerprint_namespace
            .insert(fingerprint, namespace.clone())
            .is_none()
        {
            self.seen_fingerprints.push_back((fingerprint, namespace));
        }
        if self.seen_fingerprints.len() > TICK_DEDUPE_MEMORY
            && let Some((oldest, old_namespace)) = self.seen_fingerprints.pop_front()
            && self.seen_fingerprint_namespace.get(&oldest) == Some(&old_namespace)
        {
            self.seen_fingerprint_namespace.remove(&oldest);
        }
    }
}

struct CurrentBar {
    /// Stored bar open time (first trade time, nudged +1 ms only on a same-millisecond clash).
    bar_time: Time,
    /// Actual first trade timestamp of the bar.
    first_trade_time: Time,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
    count: u32,
}

impl CurrentBar {
    fn new(bar_time: Time, trade: &Trade) -> Self {
        Self {
            bar_time,
            first_trade_time: trade.time(),
            open: trade.price(),
            high: trade.price(),
            low: trade.price(),
            close: trade.price(),
            volume: trade.quantity(),
            count: 1,
        }
    }

    fn push(&mut self, trade: &Trade) -> Result<(), TickBuildError> {
        let volume = self.volume + trade.quantity();
        if !volume.is_finite() {
            return Err(TickBuildError::InvalidBar(String::from(
                "trade volume overflow",
            )));
        }
        self.high = self.high.max(trade.price());
        self.low = self.low.min(trade.price());
        self.close = trade.price();
        self.volume = volume;
        self.count = self.count.saturating_add(1);
        Ok(())
    }

    fn closed(&self) -> Result<ClosedBar, TickBuildError> {
        ClosedBar::new(
            self.bar_time,
            self.open,
            self.high,
            self.low,
            self.close,
            self.volume,
        )
        .map_err(|error| TickBuildError::InvalidBar(error.to_string()))
    }

    fn forming(&self) -> Result<FormingBar, TickBuildError> {
        FormingBar::new(
            self.bar_time,
            self.open,
            self.high,
            self.low,
            self.close,
            self.volume,
        )
        .map_err(|error| TickBuildError::InvalidBar(error.to_string()))
    }
}

/// Incremental N-trade bar builder with bounded duplicate memory.
pub struct TickBarBuilder {
    ticks_per_bar: u32,
    dedupe: TradeDedupe,
    current: Option<CurrentBar>,
    /// Stored open time of the last closed bar (may be nudged +1 ms on a same-ms clash).
    last_closed_time: Option<Time>,
    first_trade_time: Option<Time>,
    last_trade_time: Option<Time>,
    duplicates: u64,
    late_dropped: u64,
}

impl TickBarBuilder {
    /// Creates a builder for bars of `ticks_per_bar` trades.
    ///
    /// # Errors
    ///
    /// Returns [`TickBuildError::InvalidTickCount`] when the count is outside
    /// `1..=1_000_000`.
    pub fn new(ticks_per_bar: u32) -> Result<Self, TickBuildError> {
        if !(MIN_TICKS_PER_BAR..=MAX_TICKS_PER_BAR).contains(&ticks_per_bar) {
            return Err(TickBuildError::InvalidTickCount(ticks_per_bar));
        }
        Ok(Self {
            ticks_per_bar,
            dedupe: TradeDedupe::default(),
            current: None,
            last_closed_time: None,
            first_trade_time: None,
            last_trade_time: None,
            duplicates: 0,
            late_dropped: 0,
        })
    }

    /// Builds a builder seeded with `trades` (for example trade-history backfill) and returns
    /// it together with the resulting [`TickHistory`]. Live trades can then continue from the
    /// open forming bar.
    ///
    /// # Errors
    ///
    /// Returns [`TickBuildError`] for an invalid bar size or invalid accumulated bar.
    pub fn from_history(
        ticks_per_bar: u32,
        trades: &[Trade],
    ) -> Result<(Self, TickHistory), TickBuildError> {
        let mut builder = Self::new(ticks_per_bar)?;
        let update = builder.apply_trades(trades)?;
        let history = TickHistory {
            closed: update.closed,
            forming: update.forming,
            forming_trades: update.forming_trades,
            first_trade_time: update.first_trade_time,
            last_trade_time: update.last_trade_time,
            trades: update.accepted,
            duplicates: update.duplicates,
        };
        Ok((builder, history))
    }

    /// Number of trades per bar.
    pub const fn ticks_per_bar(&self) -> u32 {
        self.ticks_per_bar
    }

    /// Number of trades in the currently open forming bar.
    pub fn forming_trades(&self) -> u32 {
        self.current.as_ref().map_or(0, |bar| bar.count)
    }

    /// Total duplicate trades skipped since the builder started.
    pub const fn duplicate_count(&self) -> u64 {
        self.duplicates
    }

    /// Total trades dropped as late since the builder started.
    pub const fn late_dropped_count(&self) -> u64 {
        self.late_dropped
    }

    /// First accepted trade time, if any trade was applied.
    pub const fn first_trade_time(&self) -> Option<Time> {
        self.first_trade_time
    }

    /// Most recent accepted trade time, if any trade was applied.
    pub const fn last_trade_time(&self) -> Option<Time> {
        self.last_trade_time
    }

    /// Applies a batch of trades (in any order; the batch is sorted ascending by time and id)
    /// and returns the closed bars completed plus the current forming bar snapshot.
    ///
    /// Duplicate trades are skipped when their venue id was already seen, or when their
    /// canonical `(time, price, quantity, side)` fingerprint matches a trade from a different
    /// id namespace or without an id (so overlaps between feeds with different id namespaces,
    /// for example Binance aggregate-trade ids vs live trade ids, are still removed). Distinct
    /// fills with unique ids in the same namespace or opaque venue ids are never collapsed by
    /// fingerprint, even when they share one millisecond and identical price/quantity/side.
    /// A trade older than the open forming bar, or older than the last closed bar from an
    /// earlier batch when no forming bar is open, is counted as late and dropped so closed
    /// history is never rewritten.
    ///
    /// # Errors
    ///
    /// Returns [`TickBuildError::InvalidBar`] when accumulated volume overflows or a bar is
    /// rejected by the core bar invariants.
    pub fn apply_trades(&mut self, trades: &[Trade]) -> Result<TickUpdate, TickBuildError> {
        // Only the boundary from *earlier* batches is a late-trade cutoff; bars closed during
        // this batch must not drop the remaining trades of a same-millisecond burst.
        let prior_last_closed_time = self.last_closed_time;
        let mut ordered: Vec<&Trade> = trades.iter().collect();
        ordered.sort_by(|left, right| compare_trades(left, right));
        let mut update = TickUpdate {
            closed: Vec::new(),
            forming: None,
            forming_trades: 0,
            accepted: 0,
            duplicates: 0,
            late_dropped: 0,
            first_trade_time: self.first_trade_time,
            last_trade_time: self.last_trade_time,
        };
        for trade in ordered {
            if self.dedupe.is_duplicate(trade) {
                update.duplicates += 1;
                continue;
            }
            self.dedupe.record(trade);
            if let Some(current) = &self.current {
                if trade.time() < current.first_trade_time {
                    // Older than the open forming bar: applying it would rewrite the bar's
                    // open time or reorder closed history, so report it as late.
                    update.late_dropped += 1;
                    continue;
                }
            } else if let Some(last_closed) = prior_last_closed_time
                && trade.time() < last_closed
            {
                // No forming bar is open and the trade predates the last closed bar from an
                // earlier batch: drop it as late instead of starting a nudged bar out of order.
                update.late_dropped += 1;
                continue;
            }
            update.accepted += 1;
            self.first_trade_time = Some(
                self.first_trade_time
                    .map_or(trade.time(), |first| first.min(trade.time())),
            );
            self.last_trade_time = Some(
                self.last_trade_time
                    .map_or(trade.time(), |last| last.max(trade.time())),
            );
            let mut completed = None;
            match &mut self.current {
                None => {
                    let mut bar_time = trade.time();
                    if let Some(last_closed) = self.last_closed_time
                        && bar_time <= last_closed
                    {
                        bar_time = last_closed.saturating_add(1);
                    }
                    self.current = Some(CurrentBar::new(bar_time, trade));
                }
                Some(current) => current.push(trade)?,
            }
            let is_complete = self
                .current
                .as_ref()
                .is_some_and(|current| current.count >= self.ticks_per_bar);
            if is_complete {
                let current = self.current.take();
                if let Some(current) = current {
                    let bar = current.closed()?;
                    self.last_closed_time = Some(bar.time());
                    completed = Some(bar);
                }
            }
            if let Some(bar) = completed {
                update.closed.push(bar);
            }
        }
        if let Some(current) = &self.current {
            update.forming = Some(current.forming()?);
            update.forming_trades = current.count;
        }
        update.first_trade_time = self.first_trade_time;
        update.last_trade_time = self.last_trade_time;
        self.duplicates = self.duplicates.saturating_add(update.duplicates as u64);
        self.late_dropped = self.late_dropped.saturating_add(update.late_dropped as u64);
        Ok(update)
    }
}

/// Builds closed tick bars and a forming bar from a trade history slice (sorted and deduped
/// internally; may be newest-first).
///
/// # Errors
///
/// Returns [`TickBuildError`] for an invalid bar size or invalid accumulated bar.
pub fn build_tick_history(
    ticks_per_bar: u32,
    trades: &[Trade],
) -> Result<TickHistory, TickBuildError> {
    let (_builder, history) = TickBarBuilder::from_history(ticks_per_bar, trades)?;
    Ok(history)
}

/// Builds closed tick bars for an older-history page whose last trade ends immediately before
/// an existing oldest bar. The leading `len % n` trades are dropped so every remaining chunk
/// is a complete bar aligned to the page's end; duplicates are removed first.
///
/// # Errors
///
/// Returns [`TickBuildError`] for an invalid bar size or invalid accumulated bar.
pub fn build_aligned_tick_bars(
    ticks_per_bar: u32,
    trades: &[Trade],
) -> Result<Vec<ClosedBar>, TickBuildError> {
    let mut ordered = sorted_unique_trades(trades);
    let per_bar = ticks_per_bar as usize;
    if per_bar == 0 || per_bar > MAX_TICKS_PER_BAR as usize {
        return Err(TickBuildError::InvalidTickCount(ticks_per_bar));
    }
    let remainder = ordered.len() % per_bar;
    if remainder > 0 {
        ordered.drain(..remainder);
    }
    if ordered.is_empty() {
        return Ok(Vec::new());
    }
    let history = build_tick_history(ticks_per_bar, &ordered)?;
    Ok(history.closed)
}

/// Sorts trades ascending by time and deterministic id tie-break and removes exact duplicates
/// (matching venue id, or identical `(time, price, quantity, side)` fingerprint from another
/// id namespace or without an id).
///
/// Finite input slices use unbounded exact sets: unlike the bounded streaming builders
/// ([`TickBarBuilder`], `crate::range::RangeBarBuilder`), a duplicate encountered after more
/// than [`TICK_DEDUPE_MEMORY`] trades in a history page must still be removed so aligned
/// backfills and older-history paging never produce duplicate bars.
pub fn sorted_unique_trades(trades: &[Trade]) -> Vec<Trade> {
    let mut ordered: Vec<Trade> = trades.to_vec();
    ordered.sort_by(compare_trades);
    let mut ids: HashSet<String> = HashSet::new();
    let mut fingerprints: HashMap<TradeFingerprint, Option<String>> = HashMap::new();
    let mut out = Vec::with_capacity(ordered.len());
    for trade in ordered {
        let observed = id_namespace(trade.id());
        if trade.id().is_some_and(|id| ids.contains(id))
            || (observed != IdNamespace::Opaque
                && fingerprints
                    .get(&TradeFingerprint::of(&trade))
                    .is_some_and(|recorded| fingerprint_is_duplicate(recorded, &observed)))
        {
            continue;
        }
        if let Some(id) = trade.id() {
            ids.insert(id.to_owned());
        }
        match observed {
            IdNamespace::Prefixed(prefix) => {
                fingerprints.insert(TradeFingerprint::of(&trade), Some(prefix));
            }
            IdNamespace::Absent => {
                fingerprints.insert(TradeFingerprint::of(&trade), None);
            }
            IdNamespace::Opaque => {}
        }
        out.push(trade);
    }
    out
}

pub(crate) fn compare_trades(left: &Trade, right: &Trade) -> std::cmp::Ordering {
    left.time()
        .cmp(&right.time())
        .then_with(|| compare_ids(left.id(), right.id()))
        .then_with(|| left.price().to_bits().cmp(&right.price().to_bits()))
        .then_with(|| left.quantity().to_bits().cmp(&right.quantity().to_bits()))
        .then_with(|| {
            let side_rank = |side: Option<TradeSide>| match side {
                Some(TradeSide::Buy) => 1u8,
                Some(TradeSide::Sell) => 2,
                None => 0,
            };
            side_rank(left.side()).cmp(&side_rank(right.side()))
        })
}

fn compare_ids(left: Option<&str>, right: Option<&str>) -> std::cmp::Ordering {
    match (left, right) {
        (Some(a), Some(b)) => match (a.parse::<u128>(), b.parse::<u128>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            _ => a.cmp(b),
        },
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

impl TickUpdate {
    #[cfg(test)]
    fn formed_first_last(&self) -> (Option<Time>, Option<Time>) {
        (self.first_trade_time, self.last_trade_time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trade(time: Time, price: f64, quantity: f64, id: &str) -> Trade {
        Trade::new(time, price, quantity, Some(TradeSide::Buy), Some(id)).expect("trade")
    }

    fn trade_no_id(time: Time, price: f64, quantity: f64) -> Trade {
        Trade::new(time, price, quantity, None, None::<String>).expect("trade")
    }

    #[test]
    fn builds_forming_and_closes_exactly_on_the_nth_trade() {
        let trades = vec![
            trade(1_000, 100.0, 1.5, "1"),
            trade(1_100, 102.0, 2.0, "2"),
            trade(1_200, 99.0, 0.5, "3"),
            trade(1_300, 101.0, 3.0, "4"),
        ];
        let (mut builder, history) = TickBarBuilder::from_history(3, &trades).expect("history");
        assert_eq!(history.closed.len(), 1);
        let bar = &history.closed[0];
        assert_eq!(bar.time(), 1_000);
        assert_eq!(bar.open(), 100.0);
        assert_eq!(bar.high(), 102.0);
        assert_eq!(bar.low(), 99.0);
        assert_eq!(bar.close(), 99.0);
        assert_eq!(bar.volume(), 4.0);
        assert_eq!(history.forming_trades, 1);
        assert_eq!(history.first_trade_time, Some(1_000));
        assert_eq!(history.last_trade_time, Some(1_300));
        let forming = history.forming.expect("forming bar");
        assert_eq!(forming.time(), 1_300);
        assert_eq!(forming.open(), 101.0);
        assert_eq!(forming.close(), 101.0);
        assert_eq!(forming.volume(), 3.0);

        // Live trades continue from the seeded forming bar: two more trades close bar 2.
        let update = builder
            .apply_trades(&[trade(1_400, 103.0, 1.0, "5"), trade(1_500, 98.0, 2.0, "6")])
            .expect("live update");
        assert_eq!(update.closed.len(), 1);
        let second = &update.closed[0];
        assert_eq!(second.time(), 1_300);
        assert_eq!(second.open(), 101.0);
        assert_eq!(second.high(), 103.0);
        assert_eq!(second.low(), 98.0);
        assert_eq!(second.close(), 98.0);
        assert_eq!(second.volume(), 6.0);
        assert_eq!(update.forming, None);
        assert_eq!(update.forming_trades, 0);
        assert_eq!(builder.forming_trades(), 0);

        // The next trade opens a fresh forming bar.
        let update = builder
            .apply_trades(&[trade(2_000, 104.0, 0.25, "7")])
            .expect("next bar");
        assert!(update.closed.is_empty());
        assert_eq!(update.forming_trades, 1);
        assert_eq!(update.forming.expect("forming").time(), 2_000);
        assert_eq!(update.formed_first_last(), (Some(1_000), Some(2_000)));
        assert_eq!(update.accepted, 1);
    }

    #[test]
    fn custom_counts_and_single_trade_bars_work() {
        let trades: Vec<Trade> = (0..5)
            .map(|index| {
                trade(
                    1_000 + index * 10,
                    100.0 + index as f64,
                    1.0,
                    &index.to_string(),
                )
            })
            .collect();
        let history = build_tick_history(1, &trades).expect("1T");
        assert_eq!(history.closed.len(), 5);
        assert!(history.forming.is_none());
        for (index, bar) in history.closed.iter().enumerate() {
            assert_eq!(bar.time(), 1_000 + index as i64 * 10);
            assert_eq!(bar.close(), 100.0 + index as f64);
        }
        let history = build_tick_history(10, &trades).expect("10T");
        assert!(history.closed.is_empty());
        assert_eq!(history.forming_trades, 5);
        assert_eq!(history.forming.expect("forming").time(), 1_000);
        assert_eq!(history.forming.expect("forming").high(), 104.0);
        assert_eq!(history.forming.expect("forming").volume(), 5.0);
    }

    #[test]
    fn invalid_tick_counts_are_rejected() {
        assert_eq!(
            TickBarBuilder::new(0).err(),
            Some(TickBuildError::InvalidTickCount(0))
        );
        assert_eq!(
            TickBarBuilder::new(1_000_001).err(),
            Some(TickBuildError::InvalidTickCount(1_000_001))
        );
        assert!(build_tick_history(0, &[]).is_err());
        assert!(build_aligned_tick_bars(1_000_001, &[]).is_err());
    }

    #[test]
    fn duplicates_by_id_and_fingerprint_are_skipped_on_replay_and_backfill() {
        let first = vec![
            trade(1_000, 100.0, 1.0, "1"),
            trade(1_100, 101.0, 1.0, "2"),
            trade_no_id(1_200, 102.0, 1.0),
        ];
        let (mut builder, history) = TickBarBuilder::from_history(2, &first).expect("history");
        assert_eq!(history.closed.len(), 1);
        assert_eq!(history.forming_trades, 1);
        // Replaying the same trades (including a repeated id with identical values and an
        // identical fingerprint trade) changes nothing.
        let replay = builder.apply_trades(&first).expect("replay");
        assert_eq!(replay.accepted, 0);
        assert_eq!(replay.duplicates, 3);
        assert_eq!(replay.late_dropped, 0);
        assert!(replay.closed.is_empty());
        assert_eq!(replay.forming_trades, 1);
        assert_eq!(builder.duplicate_count(), 3);
        // A new trade with a fresh id completes the bar.
        let update = builder
            .apply_trades(&[trade(1_300, 103.0, 2.0, "4")])
            .expect("next");
        assert_eq!(update.closed.len(), 1);
        assert_eq!(update.closed[0].time(), 1_200);
        assert_eq!(update.closed[0].close(), 103.0);
    }

    #[test]
    fn out_of_order_batches_sort_deterministically_and_late_trades_are_dropped() {
        let batch = vec![
            trade(3_000, 103.0, 1.0, "3"),
            trade(1_000, 100.0, 1.0, "1"),
            trade(2_000, 101.0, 1.0, "2"),
            trade(2_000, 104.0, 1.0, "10"),
        ];
        let history = build_tick_history(2, &batch).expect("sorted batch");
        // Sorted by time then numeric id: 1, 2, 10, 3 -> bar 1 = [1, 2] at 1000, bar 2 = [10, 3].
        assert_eq!(history.closed.len(), 2);
        assert_eq!(history.closed[0].time(), 1_000);
        assert_eq!(history.closed[0].close(), 101.0);
        assert_eq!(history.closed[0].volume(), 2.0);
        assert_eq!(history.closed[1].time(), 2_000);
        assert_eq!(history.closed[1].open(), 104.0);
        assert_eq!(history.closed[1].close(), 103.0);
        assert_eq!(history.forming, None);

        // A late trade older than the open forming bar is reported and dropped, not merged.
        let (mut builder, _) = TickBarBuilder::from_history(
            5,
            &[trade(5_000, 105.0, 1.0, "a"), trade(5_100, 106.0, 1.0, "b")],
        )
        .expect("forming");
        let update = builder
            .apply_trades(&[
                trade(4_900, 90.0, 9.0, "late"),
                trade(5_200, 107.0, 1.0, "c"),
            ])
            .expect("late update");
        assert_eq!(update.late_dropped, 1);
        assert_eq!(update.accepted, 1);
        assert_eq!(update.forming_trades, 3);
        let forming = update.forming.expect("forming");
        assert_eq!(forming.open(), 105.0);
        assert_eq!(forming.close(), 107.0);
        assert_eq!(forming.low(), 105.0, "late low was not applied");
        assert_eq!(builder.late_dropped_count(), 1);
    }

    #[test]
    fn same_millisecond_bar_starts_get_strictly_ascending_open_times() {
        let trades = vec![
            trade(1_000, 100.0, 1.0, "1"),
            trade(1_000, 101.0, 1.0, "2"),
            trade(1_000, 102.0, 1.0, "3"),
            trade(1_000, 103.0, 1.0, "4"),
        ];
        let history = build_tick_history(2, &trades).expect("same ms");
        assert_eq!(history.closed.len(), 2);
        assert_eq!(history.closed[0].time(), 1_000);
        assert_eq!(history.closed[1].time(), 1_001, "second bar nudged +1 ms");
        assert_eq!(history.first_trade_time, Some(1_000));
        assert_eq!(history.last_trade_time, Some(1_000));
        // Forming bar start is also strictly newer than the last closed bar: after two 1T
        // closes at 1000 and 1001, trades at 1001 and 1002 close at 1002 and 1003.
        let (mut builder, _) = TickBarBuilder::from_history(1, &trades[..2]).expect("1T");
        let update = builder
            .apply_trades(&[trade(1_001, 104.0, 1.0, "5"), trade(1_002, 100.0, 1.0, "6")])
            .expect("next");
        assert_eq!(update.closed.len(), 2);
        assert_eq!(update.closed[0].time(), 1_002);
        assert_eq!(update.closed[1].time(), 1_003);
        assert_eq!(update.forming, None);
        // A partial forming bar after a same-ms burst is also nudged past the last close when
        // the trade is at the last closed open time; an older trade is dropped as late.
        let (mut builder, _) = TickBarBuilder::from_history(2, &trades).expect("2T");
        let late = builder
            .apply_trades(&[trade(1_000, 90.0, 1.0, "older")])
            .expect("late");
        assert_eq!(late.accepted, 0);
        assert_eq!(late.late_dropped, 1);
        assert!(late.forming.is_none());
        let update = builder
            .apply_trades(&[trade(1_001, 105.0, 1.0, "7")])
            .expect("forming");
        assert_eq!(update.forming.expect("forming").time(), 1_002);
    }

    #[test]
    fn aligned_older_pages_drop_the_leading_remainder() {
        // 7 trades with n=3: drop 1 leading trade, leaving 6 trades -> two aligned bars at the
        // page end (times 2000 and 5000).
        let trades: Vec<Trade> = (0..7)
            .map(|index| {
                trade(
                    1_000 + index * 1_000,
                    100.0 + index as f64,
                    1.0,
                    &index.to_string(),
                )
            })
            .collect();
        let bars = build_aligned_tick_bars(3, &trades).expect("aligned page");
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[0].time(), 2_000);
        assert_eq!(bars[1].time(), 5_000);
        assert_eq!(bars[0].close(), 103.0);
        assert_eq!(bars[1].close(), 106.0);
        // Unsorted pages and duplicates are handled before alignment.
        let mut messy = trades.clone();
        messy.reverse();
        messy.push(trades[3].clone());
        let bars = build_aligned_tick_bars(3, &messy).expect("messy page");
        assert_eq!(
            bars,
            build_aligned_tick_bars(3, &trades).expect("clean page")
        );
    }

    #[test]
    fn sorted_unique_trades_is_deterministic() {
        let trades = vec![
            trade(2_000, 101.0, 1.0, "2"),
            trade(1_000, 100.0, 1.0, "1"),
            trade(1_000, 100.0, 1.0, "1"),
            trade_no_id(1_000, 100.0, 1.0),
            trade_no_id(1_000, 100.0, 1.0),
        ];
        let unique = sorted_unique_trades(&trades);
        assert_eq!(unique.len(), 3);
        assert_eq!(unique[0].id(), Some("1"));
        assert_eq!(unique[1].id(), None);
        assert_eq!(unique[2].id(), Some("2"));
    }
    #[test]
    fn cross_namespace_ids_dedupe_by_canonical_fingerprint() {
        // The same real fill delivered with two different venue id namespaces (for example
        // Binance live "t:7" and backfill "a:7") is deduplicated by its canonical
        // (time, price, quantity, side) fingerprint even though both ids are distinct.
        let mut builder = TickBarBuilder::new(2).expect("builder");
        let first = builder
            .apply_trades(&[trade(1_000, 100.0, 1.0, "t:7")])
            .expect("first");
        assert_eq!(first.accepted, 1);
        assert_eq!(first.forming_trades, 1);
        let overlap = builder
            .apply_trades(&[trade(1_000, 100.0, 1.0, "a:7")])
            .expect("overlap");
        assert_eq!(overlap.accepted, 0);
        assert_eq!(overlap.duplicates, 1);
        assert_eq!(overlap.forming_trades, 1);
        // The next distinct fill closes the bar with exactly two trades.
        let close = builder
            .apply_trades(&[trade(1_100, 101.0, 2.0, "t:8")])
            .expect("close");
        assert_eq!(close.closed.len(), 1);
        assert_eq!(close.closed[0].time(), 1_000);
        assert_eq!(close.closed[0].open(), 100.0);
        assert_eq!(close.closed[0].close(), 101.0);
        assert_eq!(close.closed[0].volume(), 3.0);
        assert_eq!(close.forming_trades, 0);
        assert_eq!(builder.duplicate_count(), 1);
        // sorted_unique_trades applies the same id + fingerprint rule.
        let unique = sorted_unique_trades(&[
            trade(1_000, 100.0, 1.0, "t:7"),
            trade(1_000, 100.0, 1.0, "a:7"),
            trade(1_000, 100.0, 1.0, "t:9"),
        ]);
        assert_eq!(unique.len(), 1);
    }

    #[test]
    fn late_trade_without_forming_bar_is_dropped_not_nudged() {
        let trades = vec![trade(1_000, 100.0, 1.0, "1"), trade(1_100, 101.0, 1.0, "2")];
        let (mut builder, history) = TickBarBuilder::from_history(2, &trades).expect("history");
        assert_eq!(history.closed.len(), 1);
        let update = builder
            .apply_trades(&[trade(900, 99.0, 5.0, "late")])
            .expect("late");
        assert_eq!(update.accepted, 0);
        assert_eq!(update.late_dropped, 1);
        assert_eq!(update.duplicates, 0);
        assert!(update.closed.is_empty());
        assert_eq!(update.forming, None);
        // A trade at the same millisecond as the last closed bar is a valid same-ms next bar
        // start and is nudged forward by 1 ms instead of being dropped.
        let update = builder
            .apply_trades(&[trade(1_000, 102.0, 2.0, "same-ms")])
            .expect("same ms");
        assert_eq!(update.accepted, 1);
        assert_eq!(update.late_dropped, 0);
        assert_eq!(update.forming.expect("forming").time(), 1_001);
    }

    #[test]
    fn distinct_same_millisecond_trades_with_unique_ids_are_not_collapsed() {
        // Binance spot aggTrades can contain multiple distinct fills in one millisecond with
        // identical (time, price, quantity, side). Their unique venue ids make them distinct;
        // fingerprint dedupe must not collapse them into one trade (10T exact-count invariant).
        let trades: Vec<Trade> = (1..=50)
            .map(|id| trade(1_000, 100.0, 1.0, &format!("a:{id}")))
            .collect();
        let unique = sorted_unique_trades(&trades);
        assert_eq!(unique.len(), 50);
        let (_builder, history) = TickBarBuilder::from_history(10, &trades).expect("history");
        assert_eq!(history.closed.len(), 5);
        assert_eq!(history.trades, 50);
        assert_eq!(history.duplicates, 0);
        assert_eq!(
            build_aligned_tick_bars(10, &trades).expect("aligned").len(),
            5
        );

        // Exact id repeats still dedupe, and cross-namespace overlap ("t:" live vs "a:" REST)
        // still dedupes by canonical fingerprint.
        let overlap = vec![
            trade(1_000, 100.0, 1.0, "a:7"),
            trade(1_000, 100.0, 1.0, "a:7"),
            trade(1_000, 100.0, 1.0, "t:7"),
        ];
        assert_eq!(sorted_unique_trades(&overlap).len(), 1);
        let (_builder, overlap_history) =
            TickBarBuilder::from_history(10, &overlap).expect("overlap history");
        assert_eq!(overlap_history.trades, 1);
        assert_eq!(overlap_history.duplicates, 2);

        // Id-less venues keep canonical fingerprint dedupe for identical trades.
        let no_id = vec![
            trade_no_id(1_000, 100.0, 1.0),
            trade_no_id(1_000, 100.0, 1.0),
        ];
        assert_eq!(sorted_unique_trades(&no_id).len(), 1);
    }

    #[test]
    fn bounded_fingerprint_eviction_keeps_cross_namespace_dedupe() {
        // More accepted same-namespace fills than TICK_DEDUPE_MEMORY with one shared
        // fingerprint must not evict the namespace entry while same-ms fills stay valid.
        let trades: Vec<Trade> = (1..=TICK_DEDUPE_MEMORY + 8)
            .map(|id| trade(1_000, 100.0, 1.0, &format!("a:{id}")))
            .collect();
        let (mut builder, history) =
            TickBarBuilder::from_history(10, &trades).expect("large same-ms history");
        assert_eq!(history.trades, trades.len());
        assert_eq!(history.duplicates, 0);
        let cross = builder
            .apply_trades(&[trade(1_000, 100.0, 1.0, "t:1")])
            .expect("cross namespace");
        assert_eq!(cross.accepted, 0);
        assert_eq!(cross.duplicates, 1);
    }
}
