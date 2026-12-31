//! Trade-derived bars for second, tick and range timeframes (P3-01, P3-05, P3-06, P3-13).
//!
//! All three bar kinds are built strictly from validated raw trades: tick bars delegate to
//! [`ochart_data::TickBarBuilder`], range bars to [`ochart_data::RangeBarBuilder`], and second
//! candles bucket trades into UTC epoch-aligned second slots. No bar is ever invented,
//! interpolated or backfilled from candles.

use std::collections::{HashSet, VecDeque};
use std::fmt;

use ochart_core::{ClosedBar, FormingBar, Time, Timeframe, Trade, TradeSide};
use ochart_data::{RangeBarBuilder, TickBarBuilder};

/// Bounded duplicate-memory window matching the data layer's builders.
const DEDUPE_MEMORY: usize = 8_192;

/// True when `timeframe` must be built from a venue's raw trade feed.
pub fn uses_trade_feed(timeframe: Timeframe) -> bool {
    timeframe.is_trade_defined() || timeframe.is_seconds()
}

/// Error returned when a trade-derived bar builder cannot be created or updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TradeBarError {
    /// Range bars need a finite, positive symbol minimum tick size.
    MissingMinTick,
    /// Tick or range size is outside the core validated bounds.
    InvalidTimeframe(String),
    /// A bar could not be constructed from the accumulated trades.
    InvalidBar(String),
}

impl fmt::Display for TradeBarError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingMinTick => formatter.write_str(
                "range bars need a positive minimum tick size; waiting for trades with distinct prices",
            ),
            Self::InvalidTimeframe(reason) | Self::InvalidBar(reason) => formatter.write_str(reason),
        }
    }
}

impl std::error::Error for TradeBarError {}

/// Summary of a trade-history backfill for any trade-derived timeframe.
#[derive(Debug, Clone, PartialEq)]
pub struct TradeBarHistory {
    /// Closed bars in ascending open-time order.
    pub closed: Vec<ClosedBar>,
    /// Provisional forming bar when trades do not complete a final bar.
    pub forming: Option<FormingBar>,
    /// Trades accumulated in the forming bar (for tick/range bars).
    pub forming_units: u32,
    /// Actual timestamp of the first accepted trade (never nudged).
    pub first_trade_time: Option<Time>,
    /// Timestamp of the last accepted trade.
    pub last_trade_time: Option<Time>,
    /// Unique trades consumed.
    pub trades: usize,
    /// Duplicate trades skipped.
    pub duplicates: usize,
    /// Trades dropped as late without rewriting closed history.
    pub late_dropped: usize,
}

/// Delta emitted when one batch of live trades is applied.
#[derive(Debug, Clone, PartialEq)]
pub struct TradeBarUpdate {
    /// Closed bars completed by this batch.
    pub closed: Vec<ClosedBar>,
    /// Provisional forming bar after this batch.
    pub forming: Option<FormingBar>,
    /// Trades accumulated in the forming bar (for tick/range bars).
    pub forming_units: u32,
    /// Unique trades accepted.
    pub accepted: usize,
    /// Duplicate trades skipped.
    pub duplicates: usize,
    /// Late trades dropped.
    pub late_dropped: usize,
    /// First accepted trade time seen by the builder.
    pub first_trade_time: Option<Time>,
    /// Latest accepted trade time seen by the builder.
    pub last_trade_time: Option<Time>,
}

/// Infers the symbol's minimum price tick from distinct observed trade prices.
///
/// Returns `None` until at least two distinct finite positive prices have been observed; no
/// synthetic tick size is assumed.
pub fn infer_min_tick(trades: &[Trade]) -> Option<f64> {
    let mut prices: Vec<f64> = trades
        .iter()
        .map(Trade::price)
        .filter(|price| price.is_finite() && *price > 0.0)
        .collect();
    prices.sort_by(f64::total_cmp);
    prices.dedup_by(|a, b| a.to_bits() == b.to_bits());
    let mut min_tick = f64::INFINITY;
    for pair in prices.windows(2) {
        let delta = pair[1] - pair[0];
        if delta.is_finite() && delta > 0.0 {
            min_tick = min_tick.min(delta);
        }
    }
    (min_tick.is_finite() && min_tick > 0.0).then_some(min_tick)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Fingerprint {
    time: Time,
    price_bits: u64,
    quantity_bits: u64,
    side: u8,
}

impl Fingerprint {
    fn of(trade: &Trade) -> Self {
        Self {
            time: trade.time(),
            price_bits: trade.price().to_bits(),
            quantity_bits: trade.quantity().to_bits(),
            side: match trade.side() {
                Some(TradeSide::Buy) => 1,
                Some(TradeSide::Sell) => 2,
                None => 0,
            },
        }
    }
}

/// Bounded id + canonical-fingerprint duplicate detector for second-candle trades.
#[derive(Default)]
struct TradeDedupe {
    ids: VecDeque<String>,
    id_set: HashSet<String>,
    fingerprints: VecDeque<Fingerprint>,
    fingerprint_set: HashSet<Fingerprint>,
}

impl TradeDedupe {
    fn is_duplicate(&self, trade: &Trade) -> bool {
        let duplicate_id = trade.id().is_some_and(|id| self.id_set.contains(id));
        duplicate_id || self.fingerprint_set.contains(&Fingerprint::of(trade))
    }

    fn record(&mut self, trade: &Trade) {
        if let Some(id) = trade.id()
            && self.id_set.insert(id.to_owned())
        {
            self.ids.push_back(id.to_owned());
            if self.ids.len() > DEDUPE_MEMORY
                && let Some(old) = self.ids.pop_front()
            {
                self.id_set.remove(&old);
            }
        }
        let fingerprint = Fingerprint::of(trade);
        if self.fingerprint_set.insert(fingerprint) {
            self.fingerprints.push_back(fingerprint);
            if self.fingerprints.len() > DEDUPE_MEMORY
                && let Some(old) = self.fingerprints.pop_front()
            {
                self.fingerprint_set.remove(&old);
            }
        }
    }
}

struct CurrentSecondBar {
    bucket: Time,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
    trades: u32,
}

impl CurrentSecondBar {
    fn new(trade: &Trade, bucket: Time) -> Self {
        let price = trade.price();
        Self {
            bucket,
            open: price,
            high: price,
            low: price,
            close: price,
            volume: trade.quantity(),
            trades: 1,
        }
    }

    fn push(&mut self, trade: &Trade) -> Result<(), TradeBarError> {
        let volume = self.volume + trade.quantity();
        if !volume.is_finite() {
            return Err(TradeBarError::InvalidBar(String::from(
                "trade volume overflow",
            )));
        }
        let price = trade.price();
        self.high = self.high.max(price);
        self.low = self.low.min(price);
        self.close = price;
        self.volume = volume;
        self.trades = self.trades.saturating_add(1);
        Ok(())
    }

    fn closed(&self) -> Result<ClosedBar, TradeBarError> {
        ClosedBar::new(
            self.bucket,
            self.open,
            self.high,
            self.low,
            self.close,
            self.volume,
        )
        .map_err(|error| TradeBarError::InvalidBar(error.to_string()))
    }

    fn forming(&self) -> Result<FormingBar, TradeBarError> {
        FormingBar::new(
            self.bucket,
            self.open,
            self.high,
            self.low,
            self.close,
            self.volume,
        )
        .map_err(|error| TradeBarError::InvalidBar(error.to_string()))
    }
}

/// Builds UTC epoch-aligned second candles from raw trades without inventing empty buckets.
pub struct SecondBarBuilder {
    timeframe: Timeframe,
    dedupe: TradeDedupe,
    current: Option<CurrentSecondBar>,
    last_closed_time: Option<Time>,
    first_trade_time: Option<Time>,
    last_trade_time: Option<Time>,
    duplicates: u64,
    late_dropped: u64,
}

impl SecondBarBuilder {
    fn new(timeframe: Timeframe) -> Self {
        Self {
            timeframe,
            dedupe: TradeDedupe::default(),
            current: None,
            last_closed_time: None,
            first_trade_time: None,
            last_trade_time: None,
            duplicates: 0,
            late_dropped: 0,
        }
    }

    fn apply_trades(&mut self, trades: &[Trade]) -> Result<TradeBarUpdate, TradeBarError> {
        let mut ordered: Vec<&Trade> = trades.iter().collect();
        ordered.sort_by(|left, right| {
            left.time()
                .cmp(&right.time())
                .then_with(|| left.price().total_cmp(&right.price()))
                .then_with(|| left.quantity().total_cmp(&right.quantity()))
                .then_with(|| left.id().cmp(&right.id()))
        });
        let mut update = TradeBarUpdate {
            closed: Vec::new(),
            forming: None,
            forming_units: 0,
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
            let Some(bucket) = self.timeframe.bucket_start(trade.time()) else {
                return Err(TradeBarError::InvalidBar(String::from(
                    "second bucket overflow",
                )));
            };
            if let Some(current) = &self.current {
                if bucket < current.bucket {
                    update.late_dropped += 1;
                    continue;
                }
            } else if self.last_closed_time.is_some_and(|last| bucket <= last) {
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
            if let Some(current) = &mut self.current {
                if current.bucket == bucket {
                    current.push(trade)?;
                } else {
                    let closed = current.closed()?;
                    self.last_closed_time = Some(closed.time());
                    update.closed.push(closed);
                    self.current = Some(CurrentSecondBar::new(trade, bucket));
                }
            } else {
                self.current = Some(CurrentSecondBar::new(trade, bucket));
            }
        }
        if let Some(current) = &self.current {
            update.forming = Some(current.forming()?);
            update.forming_units = current.trades;
        }
        update.first_trade_time = self.first_trade_time;
        update.last_trade_time = self.last_trade_time;
        self.duplicates = self.duplicates.saturating_add(update.duplicates as u64);
        self.late_dropped = self.late_dropped.saturating_add(update.late_dropped as u64);
        Ok(update)
    }
}

/// Unified incremental builder for tick, range and second bars from raw trades.
pub enum TradeBarBuilder {
    /// N-trade bars built by `ochart-data`.
    Tick(TickBarBuilder),
    /// N-minimum-tick bars built by `ochart-data`.
    Range(RangeBarBuilder),
    /// N-second UTC candles built from raw trades.
    Seconds(SecondBarBuilder),
}

impl TradeBarBuilder {
    /// Creates a builder seeded with `trades` for `timeframe`.
    ///
    /// For range bars, `min_tick` is the symbol's minimum price increment; when it is unknown,
    /// the smallest positive difference between distinct observed trade prices is used. If no
    /// such difference exists yet, [`TradeBarError::MissingMinTick`] is returned rather than
    /// inventing a tick size or bars.
    pub fn from_trades(
        timeframe: Timeframe,
        min_tick: Option<f64>,
        trades: &[Trade],
    ) -> Result<(Self, TradeBarHistory), TradeBarError> {
        if let Some(count) = timeframe.tick_count() {
            let (builder, history) = TickBarBuilder::from_history(count, trades)
                .map_err(|error| TradeBarError::InvalidBar(error.to_string()))?;
            return Ok((
                Self::Tick(builder),
                TradeBarHistory {
                    closed: history.closed,
                    forming: history.forming,
                    forming_units: history.forming_trades,
                    first_trade_time: history.first_trade_time,
                    last_trade_time: history.last_trade_time,
                    trades: history.trades,
                    duplicates: history.duplicates,
                    late_dropped: 0,
                },
            ));
        }
        if let Some(count) = timeframe.range_count() {
            let tick = min_tick
                .or_else(|| infer_min_tick(trades))
                .ok_or(TradeBarError::MissingMinTick)?;
            let (builder, history) = RangeBarBuilder::from_history(count, tick, trades)
                .map_err(|error| TradeBarError::InvalidBar(error.to_string()))?;
            return Ok((
                Self::Range(builder),
                TradeBarHistory {
                    closed: history.closed,
                    forming: history.forming,
                    forming_units: history.forming_trades,
                    first_trade_time: history.first_trade_time,
                    last_trade_time: history.last_trade_time,
                    trades: history.trades,
                    duplicates: history.duplicates,
                    late_dropped: history.late_dropped,
                },
            ));
        }
        if timeframe.is_seconds() {
            let mut builder = SecondBarBuilder::new(timeframe);
            let update = builder.apply_trades(trades)?;
            return Ok((
                Self::Seconds(builder),
                TradeBarHistory {
                    closed: update.closed,
                    forming: update.forming,
                    forming_units: update.forming_units,
                    first_trade_time: update.first_trade_time,
                    last_trade_time: update.last_trade_time,
                    trades: update.accepted,
                    duplicates: update.duplicates,
                    late_dropped: update.late_dropped,
                },
            ));
        }
        Err(TradeBarError::InvalidTimeframe(format!(
            "{} is not a trade-derived timeframe",
            timeframe.display_code()
        )))
    }

    /// Applies one batch of live or backfilled trades.
    pub fn apply_trades(&mut self, trades: &[Trade]) -> Result<TradeBarUpdate, TradeBarError> {
        match self {
            Self::Tick(builder) => {
                let update = builder
                    .apply_trades(trades)
                    .map_err(|error| TradeBarError::InvalidBar(error.to_string()))?;
                Ok(TradeBarUpdate {
                    closed: update.closed,
                    forming: update.forming,
                    forming_units: update.forming_trades,
                    accepted: update.accepted,
                    duplicates: update.duplicates,
                    late_dropped: update.late_dropped,
                    first_trade_time: update.first_trade_time,
                    last_trade_time: update.last_trade_time,
                })
            }
            Self::Range(builder) => {
                let update = builder
                    .apply_trades(trades)
                    .map_err(|error| TradeBarError::InvalidBar(error.to_string()))?;
                Ok(TradeBarUpdate {
                    closed: update.closed,
                    forming: update.forming,
                    forming_units: update.forming_trades,
                    accepted: update.accepted,
                    duplicates: update.duplicates,
                    late_dropped: update.late_dropped,
                    first_trade_time: update.first_trade_time,
                    last_trade_time: update.last_trade_time,
                })
            }
            Self::Seconds(builder) => builder.apply_trades(trades),
        }
    }

    /// First accepted trade time seen by this builder.
    pub fn first_trade_time(&self) -> Option<Time> {
        match self {
            Self::Tick(builder) => builder.first_trade_time(),
            Self::Range(builder) => builder.first_trade_time(),
            Self::Seconds(builder) => builder.first_trade_time,
        }
    }

    /// Minimum price tick used by a range builder, when any.
    pub fn min_tick(&self) -> Option<f64> {
        match self {
            Self::Range(builder) => Some(builder.min_tick()),
            _ => None,
        }
    }

    /// True when this builder produces range bars.
    pub fn is_range(&self) -> bool {
        matches!(self, Self::Range(_))
    }
}
