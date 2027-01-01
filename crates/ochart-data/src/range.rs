//! Deterministic N-minimum-tick range bars built from validated raw trades.
//!
//! A range bar closes as soon as a trade price reaches or crosses `n` minimum price ticks from
//! the bar's reference price (the first trade price of the bar, i.e. its open). Open is the
//! first trade price, close is the triggering trade price, high/low are the trade price extrema,
//! volume is the sum of base quantities, and the bar open time is the first trade time. While
//! no trade has reached the threshold the bar is a provisional [`FormingBar`]. Range bars are
//! built from raw trades only - never synthesized or interpolated from candles.
//!
//! Trades are sorted ascending by time and deterministic id tie-break within each batch, then
//! deduplicated by venue id, or by canonical `(time, price, quantity, side)` fingerprint
//! across different id namespaces / id-less trades, using the same bounded memory as
//! [`crate::tick::TickBarBuilder`]. Trades older than the open forming
//! bar (or older than the last closed bar when no forming bar is open) are counted as late and
//! dropped so closed history is never rewritten. Because [`ClosedBar`] timestamps must be
//! strictly ascending and unique, a bar whose first trade shares the exact millisecond of the
//! previous closed bar's open time has its stored open time nudged forward by one millisecond;
//! [`RangeHistory::first_trade_time`] always reports the un-nudged first trade time.

use std::fmt;

use ochart_core::{ClosedBar, FormingBar, MAX_RANGES_PER_BAR, MIN_RANGES_PER_BAR, Time, Trade};

use crate::tick::{TradeDedupe, compare_trades, sorted_unique_trades};

/// Relative tolerance applied to the minimum-tick threshold to absorb decimal floating-point
/// rounding (for example `0.1 * 10` vs `1.0`).
const THRESHOLD_EPSILON_REL: f64 = 1e-9;

/// Error returned when range bars cannot be constructed.
#[derive(Debug, Clone, PartialEq)]
pub enum RangeBuildError {
    /// The requested range size is outside `1..=1_000_000` minimum ticks.
    InvalidRangeTicks(u32),
    /// The minimum tick size is non-finite or non-positive, or the resulting threshold is
    /// non-finite.
    InvalidMinTick(f64),
    /// A bar could not be built from the accumulated trades (for example volume overflow).
    InvalidBar(String),
}

impl fmt::Display for RangeBuildError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRangeTicks(count) => write!(
                formatter,
                "range bar size must be between {MIN_RANGES_PER_BAR} and {MAX_RANGES_PER_BAR} minimum ticks (got {count})"
            ),
            Self::InvalidMinTick(tick) => {
                write!(
                    formatter,
                    "invalid minimum tick size {tick}: must be finite and positive"
                )
            }
            Self::InvalidBar(reason) => write!(formatter, "invalid range bar: {reason}"),
        }
    }
}

impl std::error::Error for RangeBuildError {}

/// Summary of a range-bar backfill built from raw trades.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeHistory {
    /// Closed range bars in ascending open-time order.
    pub closed: Vec<ClosedBar>,
    /// Provisional forming bar when the last trade has not reached the threshold.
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
    /// Trades dropped as late without rewriting closed history.
    pub late_dropped: usize,
}

/// Delta emitted by applying one batch of live or backfilled trades to a [`RangeBarBuilder`].
#[derive(Debug, Clone, PartialEq)]
pub struct RangeUpdate {
    /// Closed range bars completed by this batch, in ascending order.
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

struct CurrentRangeBar {
    /// Stored bar open time (first trade time, nudged +1 ms only on a same-millisecond clash).
    bar_time: Time,
    /// Actual first trade timestamp of the bar.
    first_trade_time: Time,
    /// Reference price from which the minimum-tick threshold is measured (the bar open).
    reference: f64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
    count: u32,
}

impl CurrentRangeBar {
    fn new(bar_time: Time, trade: &Trade) -> Self {
        let price = trade.price();
        Self {
            bar_time,
            first_trade_time: trade.time(),
            reference: price,
            open: price,
            high: price,
            low: price,
            close: price,
            volume: trade.quantity(),
            count: 1,
        }
    }

    fn push(&mut self, trade: &Trade) -> Result<(), RangeBuildError> {
        let volume = self.volume + trade.quantity();
        if !volume.is_finite() {
            return Err(RangeBuildError::InvalidBar(String::from(
                "trade volume overflow",
            )));
        }
        let price = trade.price();
        self.high = self.high.max(price);
        self.low = self.low.min(price);
        self.close = price;
        self.volume = volume;
        self.count = self.count.saturating_add(1);
        Ok(())
    }

    fn reached_threshold(&self, price: f64, threshold: f64) -> bool {
        let epsilon = threshold * THRESHOLD_EPSILON_REL;
        price >= self.reference + threshold - epsilon
            || price <= self.reference - threshold + epsilon
    }

    fn closed(&self) -> Result<ClosedBar, RangeBuildError> {
        ClosedBar::new(
            self.bar_time,
            self.open,
            self.high,
            self.low,
            self.close,
            self.volume,
        )
        .map_err(|error| RangeBuildError::InvalidBar(error.to_string()))
    }

    fn forming(&self) -> Result<FormingBar, RangeBuildError> {
        FormingBar::new(
            self.bar_time,
            self.open,
            self.high,
            self.low,
            self.close,
            self.volume,
        )
        .map_err(|error| RangeBuildError::InvalidBar(error.to_string()))
    }
}

/// Incremental range-bar builder with bounded duplicate memory.
pub struct RangeBarBuilder {
    range_ticks: u32,
    min_tick: f64,
    threshold: f64,
    dedupe: TradeDedupe,
    current: Option<CurrentRangeBar>,
    last_closed_time: Option<Time>,
    first_trade_time: Option<Time>,
    last_trade_time: Option<Time>,
    duplicates: u64,
    late_dropped: u64,
}

impl RangeBarBuilder {
    /// Creates a builder for bars spanning `range_ticks` minimum price ticks of size `min_tick`.
    ///
    /// # Errors
    ///
    /// Returns [`RangeBuildError::InvalidRangeTicks`] or [`RangeBuildError::InvalidMinTick`]
    /// for invalid parameters.
    pub fn new(range_ticks: u32, min_tick: f64) -> Result<Self, RangeBuildError> {
        if !(MIN_RANGES_PER_BAR..=MAX_RANGES_PER_BAR).contains(&range_ticks) {
            return Err(RangeBuildError::InvalidRangeTicks(range_ticks));
        }
        if !min_tick.is_finite() || min_tick <= 0.0 {
            return Err(RangeBuildError::InvalidMinTick(min_tick));
        }
        let threshold = f64::from(range_ticks) * min_tick;
        if !threshold.is_finite() || threshold <= 0.0 {
            return Err(RangeBuildError::InvalidMinTick(min_tick));
        }
        Ok(Self {
            range_ticks,
            min_tick,
            threshold,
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
    /// it together with the resulting [`RangeHistory`].
    ///
    /// # Errors
    ///
    /// Returns [`RangeBuildError`] for invalid parameters or invalid accumulated bars.
    pub fn from_history(
        range_ticks: u32,
        min_tick: f64,
        trades: &[Trade],
    ) -> Result<(Self, RangeHistory), RangeBuildError> {
        let mut builder = Self::new(range_ticks, min_tick)?;
        let update = builder.apply_trades(trades)?;
        let history = RangeHistory {
            closed: update.closed,
            forming: update.forming,
            forming_trades: update.forming_trades,
            first_trade_time: update.first_trade_time,
            last_trade_time: update.last_trade_time,
            trades: update.accepted,
            duplicates: update.duplicates,
            late_dropped: update.late_dropped,
        };
        Ok((builder, history))
    }

    /// Minimum price ticks per bar.
    pub const fn range_ticks(&self) -> u32 {
        self.range_ticks
    }

    /// Minimum price increment of the symbol, in price units.
    pub const fn min_tick(&self) -> f64 {
        self.min_tick
    }

    /// Price distance required to close a bar from its reference price.
    pub const fn threshold(&self) -> f64 {
        self.threshold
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

    /// Applies a batch of trades (sorted ascending by time and deterministic id tie-break)
    /// and returns the closed bars completed plus the current forming bar snapshot.
    ///
    /// Duplicates are skipped when their venue id was already seen **or** their canonical
    /// `(time, price, quantity, side)` fingerprint matches an already-seen trade, using a
    /// bounded [`TICK_DEDUPE_MEMORY`] window. A trade older than the open forming bar, or older
    /// than the last closed bar when no forming bar is open, is counted as late and dropped.
    ///
    /// # Errors
    ///
    /// Returns [`RangeBuildError::InvalidBar`] when accumulated volume overflows or a bar is
    /// rejected by the core bar invariants.
    pub fn apply_trades(&mut self, trades: &[Trade]) -> Result<RangeUpdate, RangeBuildError> {
        let mut ordered: Vec<&Trade> = trades.iter().collect();
        ordered.sort_by(|left, right| compare_trades(left, right));
        let mut update = RangeUpdate {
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
                    update.late_dropped += 1;
                    continue;
                }
            } else if let Some(last_closed) = self.last_closed_time
                && trade.time() < last_closed
            {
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
                    self.current = Some(CurrentRangeBar::new(bar_time, trade));
                }
                Some(current) => current.push(trade)?,
            }
            let triggered = self.current.as_ref().is_some_and(|current| {
                current.count >= 2 && current.reached_threshold(trade.price(), self.threshold)
            });
            if triggered && let Some(current) = self.current.take() {
                let bar = current.closed()?;
                self.last_closed_time = Some(bar.time());
                completed = Some(bar);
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

/// Builds closed range bars and a forming bar from a trade history slice (sorted and deduped
/// internally; may be newest-first).
///
/// # Errors
///
/// Returns [`RangeBuildError`] for invalid parameters or invalid accumulated bars.
pub fn build_range_history(
    range_ticks: u32,
    min_tick: f64,
    trades: &[Trade],
) -> Result<RangeHistory, RangeBuildError> {
    let (_builder, history) = RangeBarBuilder::from_history(range_ticks, min_tick, trades)?;
    Ok(history)
}

/// Builds closed range bars for an older-history page of raw trades.
///
/// # Errors
///
/// Returns [`RangeBuildError`] for invalid parameters or invalid accumulated bars.
pub fn build_aligned_range_bars(
    range_ticks: u32,
    min_tick: f64,
    trades: &[Trade],
) -> Result<Vec<ClosedBar>, RangeBuildError> {
    let ordered = sorted_unique_trades(trades);
    let history = build_range_history(range_ticks, min_tick, &ordered)?;
    Ok(history.closed)
}
