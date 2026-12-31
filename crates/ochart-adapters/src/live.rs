//! Stateful live-update helpers: candle rollover and base-to-target aggregation.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use ochart_core::{BarUpdate, ClosedBar, FormingBar, SeriesKey, SessionCalendar, Time, Timeframe};
use ochart_sdk::AdapterError;

use crate::parse::{BarStatus, RawBar, adapter_error, aggregate_batch};

/// Result of feeding one candle update into a [Rollover] state machine.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RolloverOutcome {
    /// The update was older than the tracked bucket and is ignored.
    Ignored,
    /// First update for a bucket, or a refresh of the current forming bucket.
    Forming(FormingBar),
    /// The bucket advanced by exactly one timeframe: the previous bucket is complete.
    Rollover(ClosedBar, FormingBar),
    /// The bucket jumped forward: the previous bucket was not fully observed and is dropped.
    Gap(FormingBar),
}

/// Tracks the current forming bucket for venues whose WebSocket candles have no closed flag.
#[derive(Debug, Default)]
pub(crate) struct Rollover {
    current: Option<(Time, FormingBar)>,
}

impl Rollover {
    pub fn new() -> Self {
        Self { current: None }
    }

    pub fn update(
        &mut self,
        timeframe: Timeframe,
        raw: RawBar,
        adapter: &'static str,
    ) -> Result<RolloverOutcome, AdapterError> {
        let time = raw.time;
        let bar = FormingBar::new(time, raw.open, raw.high, raw.low, raw.close, raw.volume)
            .map_err(|error| {
                adapter_error(adapter, format!("invalid live candle at {time}: {error}"))
            })?;
        let Some(duration) = timeframe.duration_ms() else {
            return Err(adapter_error(
                adapter,
                format!("tick timeframe {timeframe} is not supported by candle rollover"),
            ));
        };
        let next = match &self.current {
            None => RolloverOutcome::Forming(bar),
            Some((previous_time, previous_bar)) => {
                if time < *previous_time {
                    return Ok(RolloverOutcome::Ignored);
                }
                if time == *previous_time {
                    RolloverOutcome::Forming(bar)
                } else if Some(time) == previous_time.checked_add(duration) {
                    let closed = ClosedBar::new(
                        *previous_time,
                        previous_bar.open(),
                        previous_bar.high(),
                        previous_bar.low(),
                        previous_bar.close(),
                        previous_bar.volume(),
                    )
                    .map_err(|error| {
                        adapter_error(adapter, format!("invalid closed live candle: {error}"))
                    })?;
                    RolloverOutcome::Rollover(closed, bar)
                } else {
                    RolloverOutcome::Gap(bar)
                }
            }
        };
        if !matches!(next, RolloverOutcome::Ignored) {
            self.current = Some((time, bar));
        }
        Ok(next)
    }
}

/// Per-series rollover states shared by the adapter handle.
#[derive(Debug, Default)]
pub(crate) struct RolloverStore {
    states: Mutex<HashMap<SeriesKey, Rollover>>,
}

impl RolloverStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(
        &self,
        series: &SeriesKey,
        timeframe: Timeframe,
        raw: RawBar,
        adapter: &'static str,
    ) -> Result<RolloverOutcome, AdapterError> {
        let mut guard = self
            .states
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = guard.entry(series.clone()).or_default();
        state.update(timeframe, raw, adapter)
    }
}

/// One base-timeframe update fed to the live aggregator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BaseUpdate {
    /// A completed base-interval candle.
    Closed(ClosedBar),
    /// A provisional base-interval candle.
    Forming(FormingBar),
}

pub(crate) fn outcome_to_updates(series: &SeriesKey, outcome: RolloverOutcome) -> Vec<BarUpdate> {
    match outcome {
        RolloverOutcome::Ignored => Vec::new(),
        RolloverOutcome::Forming(bar) => vec![BarUpdate::Forming(series.clone(), bar)],
        RolloverOutcome::Rollover(closed, forming) => vec![
            BarUpdate::Closed(series.clone(), closed),
            BarUpdate::Forming(series.clone(), forming),
        ],
        RolloverOutcome::Gap(forming) => vec![BarUpdate::Forming(series.clone(), forming)],
    }
}

fn outcome_to_base_updates(outcome: RolloverOutcome) -> Vec<BaseUpdate> {
    match outcome {
        RolloverOutcome::Ignored => Vec::new(),
        RolloverOutcome::Forming(bar) => vec![BaseUpdate::Forming(bar)],
        RolloverOutcome::Rollover(closed, forming) => {
            vec![BaseUpdate::Closed(closed), BaseUpdate::Forming(forming)]
        }
        RolloverOutcome::Gap(forming) => vec![BaseUpdate::Forming(forming)],
    }
}

/// Emits one parsed base-timeframe candle directly or through the live aggregator.
pub(crate) fn dispatch_live(
    aggregator: &LiveAggregator,
    series: &SeriesKey,
    base_tf: Timeframe,
    target_tf: Timeframe,
    raw: RawBar,
) -> Result<Vec<BarUpdate>, AdapterError> {
    if base_tf == target_tf {
        return match raw.status {
            BarStatus::Closed => Ok(vec![BarUpdate::Closed(series.clone(), raw.to_closed()?)]),
            BarStatus::Forming => Ok(vec![BarUpdate::Forming(series.clone(), raw.to_forming()?)]),
        };
    }
    let update = match raw.status {
        BarStatus::Closed => BaseUpdate::Closed(raw.to_closed()?),
        BarStatus::Forming => BaseUpdate::Forming(raw.to_forming()?),
    };
    aggregator.apply(series, base_tf, target_tf, update)
}

/// Converts a rollover outcome to target updates, aggregating when the target is derived.
pub(crate) fn feed_rollover_outcome(
    aggregator: &LiveAggregator,
    series: &SeriesKey,
    base_tf: Timeframe,
    target_tf: Timeframe,
    outcome: RolloverOutcome,
) -> Result<Vec<BarUpdate>, AdapterError> {
    if base_tf == target_tf {
        return Ok(outcome_to_updates(series, outcome));
    }
    let mut out = Vec::new();
    for base in outcome_to_base_updates(outcome) {
        out.extend(aggregator.apply(series, base_tf, target_tf, base)?);
    }
    Ok(out)
}

struct AggregateState {
    closed_base: BTreeMap<Time, ClosedBar>,
    forming_base: Option<FormingBar>,
    last_emitted_closed: Option<Time>,
}

impl AggregateState {
    fn new() -> Self {
        Self {
            closed_base: BTreeMap::new(),
            forming_base: None,
            last_emitted_closed: None,
        }
    }

    fn latest_time(&self) -> Option<Time> {
        let closed_latest = self.closed_base.last_key_value().map(|(time, _)| *time);
        let forming_latest = self.forming_base.map(|bar| bar.time());
        match (closed_latest, forming_latest) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }
}

/// Incrementally aggregates base-timeframe live candles into a derived OChart timeframe.
///
/// Only complete base intervals produce closed target bars; the forming base bar produces a
/// forming target bar. State is bounded to roughly two target buckets per series. Closed
/// target bars are emitted exactly once and only when every base interval in the bucket was
/// observed, so gaps never produce a partial closed bar.
pub(crate) struct LiveAggregator {
    adapter: &'static str,
    session: SessionCalendar,
    states: Mutex<HashMap<SeriesKey, AggregateState>>,
}

impl LiveAggregator {
    pub fn with_session(adapter: &'static str, session: SessionCalendar) -> Self {
        Self {
            adapter,
            session,
            states: Mutex::new(HashMap::new()),
        }
    }

    pub fn apply(
        &self,
        series: &SeriesKey,
        base_tf: Timeframe,
        target_tf: Timeframe,
        update: BaseUpdate,
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        if target_tf.duration_ms().is_none() {
            return Err(adapter_error(
                self.adapter,
                format!(
                    "trade-defined timeframe {target_tf} is not supported by candle aggregation"
                ),
            ));
        }
        let mut guard = self
            .states
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = guard
            .entry(series.clone())
            .or_insert_with(AggregateState::new);
        let mut latest_time = state.latest_time();
        match update {
            BaseUpdate::Closed(bar) => {
                let time = bar.time();
                if state
                    .forming_base
                    .as_ref()
                    .is_some_and(|forming| forming.time() <= time)
                {
                    state.forming_base = None;
                }
                state.closed_base.insert(time, bar);
                latest_time = Some(latest_time.map_or(time, |latest| latest.max(time)));
            }
            BaseUpdate::Forming(bar) => {
                let time = bar.time();
                if state.closed_base.range(time..).next().is_some() {
                    return Ok(Vec::new());
                }
                if state
                    .forming_base
                    .as_ref()
                    .is_some_and(|forming| forming.time() > time)
                {
                    return Ok(Vec::new());
                }
                if let Some(latest) = latest_time
                    && let (Some(latest_bucket), Some(bucket)) = (
                        target_tf.bucket_start_with_session(latest, &self.session),
                        target_tf.bucket_start_with_session(time, &self.session),
                    )
                    && bucket < latest_bucket
                {
                    return Ok(Vec::new());
                }
                state.forming_base = Some(bar);
                latest_time = Some(latest_time.map_or(time, |latest| latest.max(time)));
            }
        }
        let Some(latest) = latest_time else {
            return Ok(Vec::new());
        };
        let Some(target_bucket) = target_tf.bucket_start_with_session(latest, &self.session) else {
            return Ok(Vec::new());
        };
        // Use the true previous bucket start (calendar months and session weeks vary in
        // length) so base bars are not evicted before their target bar closes.
        let previous_bucket = target_bucket.checked_sub(1).and_then(|just_before| {
            target_tf.bucket_start_with_session(just_before, &self.session)
        });
        if let Some(previous_bucket) = previous_bucket {
            state.closed_base.retain(|time, _| *time >= previous_bucket);
            if state
                .forming_base
                .as_ref()
                .is_some_and(|forming| forming.time() < previous_bucket)
            {
                state.forming_base = None;
            }
        }
        let closed_base: Vec<ClosedBar> = state.closed_base.values().copied().collect();
        let (closed_targets, forming_target) = aggregate_batch(
            base_tf,
            target_tf,
            &closed_base,
            state.forming_base.as_ref(),
            self.adapter,
            self.session,
        )?;
        let mut out = Vec::new();
        for bar in closed_targets {
            if state
                .last_emitted_closed
                .is_none_or(|last| bar.time() > last)
            {
                state.last_emitted_closed = Some(bar.time());
                out.push(BarUpdate::Closed(series.clone(), bar));
            }
        }
        if let Some(bar) = forming_target
            && state
                .last_emitted_closed
                .is_none_or(|last| bar.time() > last)
        {
            out.push(BarUpdate::Forming(series.clone(), bar));
        }
        Ok(out)
    }
}

/// Dispatches a rollover outcome of a base timeframe into a derived target.
#[cfg(test)]
fn rollover_chain(
    aggregator: &LiveAggregator,
    rollover: &mut Rollover,
    series: &SeriesKey,
    base_tf: Timeframe,
    target_tf: Timeframe,
    time: Time,
    price: f64,
) -> Result<Vec<BarUpdate>, AdapterError> {
    let raw = RawBar::new(
        time,
        price,
        price + 2.0,
        price - 1.0,
        price + 0.5,
        1.0,
        BarStatus::Forming,
    )?;
    let outcome = rollover.update(base_tf, raw, "test")?;
    feed_rollover_outcome(aggregator, series, base_tf, target_tf, outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochart_core::Weekday;

    fn series(tf: Timeframe) -> SeriesKey {
        SeriesKey::new("DEMO", "TEST", tf).expect("series")
    }

    fn base_closed(time: Time, value: f64) -> BaseUpdate {
        BaseUpdate::Closed(
            ClosedBar::new(time, value, value + 2.0, value - 1.0, value + 0.5, 1.0).expect("bar"),
        )
    }

    fn base_forming(time: Time, value: f64) -> BaseUpdate {
        BaseUpdate::Forming(
            FormingBar::new(time, value, value + 3.0, value - 1.0, value + 1.0, 2.0).expect("bar"),
        )
    }

    #[test]
    fn rollover_tracks_first_same_adjacent_gap_and_stale() {
        let mut rollover = Rollover::new();
        let minute = 60_000;
        let raw = |time, open, high, low, close, volume| {
            RawBar::new(time, open, high, low, close, volume, BarStatus::Forming).expect("raw bar")
        };
        let first = rollover
            .update(Timeframe::M1, raw(0, 10.0, 12.0, 9.0, 11.0, 1.0), "test")
            .expect("first");
        assert!(matches!(first, RolloverOutcome::Forming(bar) if bar.time() == 0));

        let same = rollover
            .update(Timeframe::M1, raw(0, 10.0, 13.0, 9.0, 12.0, 2.0), "test")
            .expect("same");
        assert!(matches!(same, RolloverOutcome::Forming(bar) if bar.high() == 13.0));

        let next = rollover
            .update(
                Timeframe::M1,
                raw(minute, 12.0, 14.0, 11.0, 13.0, 1.0),
                "test",
            )
            .expect("next");
        match next {
            RolloverOutcome::Rollover(closed, forming) => {
                assert_eq!(closed.time(), 0);
                assert_eq!(closed.close(), 12.0);
                assert_eq!(closed.volume(), 2.0);
                assert_eq!(forming.time(), minute);
            }
            other => panic!("expected rollover, got {other:?}"),
        }

        let stale = rollover
            .update(Timeframe::M1, raw(0, 1.0, 2.0, 0.5, 1.5, 1.0), "test")
            .expect("stale");
        assert_eq!(stale, RolloverOutcome::Ignored);

        let gap = rollover
            .update(
                Timeframe::M1,
                raw(5 * minute, 13.0, 15.0, 12.0, 14.0, 1.0),
                "test",
            )
            .expect("gap");
        // The gap drops the previous partially observed bucket instead of closing it.
        assert!(matches!(gap, RolloverOutcome::Gap(bar) if bar.time() == 5 * minute));

        let invalid = RawBar {
            time: 6 * minute,
            open: 14.0,
            high: 10.0,
            low: 9.0,
            close: 11.0,
            volume: 1.0,
            status: BarStatus::Forming,
        };
        assert!(rollover.update(Timeframe::M1, invalid, "test").is_err());
    }

    #[test]
    fn rollover_store_keeps_series_separate() {
        let store = RolloverStore::new();
        let a = series(Timeframe::M1);
        let b = SeriesKey::new("DEMO", "OTHER", Timeframe::M1).expect("series");
        let raw = |time, open| {
            RawBar::new(
                time,
                open,
                open + 2.0,
                open - 1.0,
                open + 1.0,
                1.0,
                BarStatus::Forming,
            )
            .expect("raw bar")
        };
        let outcome_a = store
            .update(&a, Timeframe::M1, raw(0, 10.0), "test")
            .expect("a");
        assert!(matches!(outcome_a, RolloverOutcome::Forming(_)));
        let outcome_b = store
            .update(&b, Timeframe::M1, raw(60_000, 20.0), "test")
            .expect("b");
        match outcome_b {
            RolloverOutcome::Forming(bar) => assert_eq!(bar.time(), 60_000),
            other => panic!("expected forming, got {other:?}"),
        }
    }

    #[test]
    fn aggregator_closes_only_complete_target_buckets() {
        let aggregator = LiveAggregator::with_session("test", SessionCalendar::utc());
        let target = series(Timeframe::M5);
        let minute = 60_000;
        let mut updates = Vec::new();
        for index in 0..4 {
            updates.extend(
                aggregator
                    .apply(
                        &target,
                        Timeframe::M1,
                        Timeframe::M5,
                        base_closed(index * minute, 10.0 + index as f64),
                    )
                    .expect("apply"),
            );
        }
        // Four closed candles are not enough for a closed 5m bar.
        assert!(updates.is_empty());
        updates.extend(
            aggregator
                .apply(
                    &target,
                    Timeframe::M1,
                    Timeframe::M5,
                    base_closed(4 * minute, 14.0),
                )
                .expect("apply"),
        );
        assert_eq!(updates.len(), 1);
        match &updates[0] {
            BarUpdate::Closed(key, bar) => {
                assert_eq!(key, &target);
                assert_eq!(bar.time(), 0);
                assert_eq!(bar.open(), 10.0);
                assert_eq!(bar.high(), 16.0);
                assert_eq!(bar.low(), 9.0);
                assert_eq!(bar.close(), 14.5);
                assert_eq!(bar.volume(), 5.0);
            }
            other => panic!("expected closed, got {other:?}"),
        }

        // Re-sending an old closed candle does not re-emit the closed bar.
        let repeat = aggregator
            .apply(&target, Timeframe::M1, Timeframe::M5, base_closed(0, 10.0))
            .expect("repeat");
        assert!(repeat.is_empty());

        // Forming candle in the next bucket yields a forming 5m bar only.
        let forming = aggregator
            .apply(
                &target,
                Timeframe::M1,
                Timeframe::M5,
                base_forming(5 * minute, 15.0),
            )
            .expect("forming");
        assert_eq!(forming.len(), 1);
        match &forming[0] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), 5 * minute);
                assert_eq!(bar.open(), 15.0);
                assert_eq!(bar.close(), 16.0);
                assert_eq!(bar.volume(), 2.0);
            }
            other => panic!("expected forming, got {other:?}"),
        }
    }

    #[test]
    fn aggregator_rollover_emits_closed_week_and_forming_week() {
        let epoch_thursday =
            SessionCalendar::new("UTC", 0, Weekday::Thursday).expect("epoch Thursday session");
        let aggregator = LiveAggregator::with_session("test", epoch_thursday);
        let weekly = series(Timeframe::W1);
        let hour = 3_600_000;
        let mut rollover = Rollover::new();
        let start = 1_767_225_600_000_i64; // Thursday 2026-01-01T00:00:00Z
        let mut all = Vec::new();
        for hour_index in 0..(7 * 24 + 2) {
            let time = start + hour_index * hour;
            let price = 100.0 + hour_index as f64 * 0.1;
            all.extend(
                rollover_chain(
                    &aggregator,
                    &mut rollover,
                    &weekly,
                    Timeframe::H1,
                    Timeframe::W1,
                    time,
                    price,
                )
                .expect("chain"),
            );
        }
        let closed: Vec<_> = all
            .iter()
            .filter_map(|update| match update {
                BarUpdate::Closed(_, bar) => Some(*bar),
                BarUpdate::Forming(..) => None,
            })
            .collect();
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].time(), start);
        assert_eq!(closed[0].volume(), 168.0);
        let forming: Vec<_> = all
            .iter()
            .filter_map(|update| match update {
                BarUpdate::Forming(_, bar) => Some(*bar),
                BarUpdate::Closed(..) => None,
            })
            .collect();
        let last = forming.last().expect("forming updates");
        assert_eq!(last.time(), start + 7 * 24 * hour);
        assert_eq!(last.volume(), 2.0);
    }

    #[test]
    fn aggregator_gap_never_closes_partial_bucket() {
        let aggregator = LiveAggregator::with_session("test", SessionCalendar::utc());
        let daily = series(Timeframe::D1);
        let hour = 3_600_000;
        let start = 1_767_225_600_000_i64;
        for hour_index in 0..12 {
            let updates = aggregator
                .apply(
                    &daily,
                    Timeframe::H1,
                    Timeframe::D1,
                    base_closed(start + hour_index * hour, 100.0),
                )
                .expect("apply");
            assert!(updates.is_empty(), "partial day must not close");
        }
        // Jump to the next day: the previous day lacked 12 hours, so it must not become closed.
        let next_day = start + 24 * hour;
        let updates = aggregator
            .apply(
                &daily,
                Timeframe::H1,
                Timeframe::D1,
                base_forming(next_day, 100.0),
            )
            .expect("apply");
        assert!(updates.iter().all(|update| update.is_forming()));
        assert_eq!(updates.len(), 1);
        if let BarUpdate::Forming(_, bar) = &updates[0] {
            assert_eq!(bar.time(), next_day);
        }
    }
    #[test]
    fn aggregator_closes_31_day_calendar_month_before_february_starts() {
        let aggregator = LiveAggregator::with_session("test", SessionCalendar::utc());
        let monthly = series(Timeframe::Months(1));
        let day = 86_400_000;
        let jan1 = 1_767_225_600_000_i64;
        let feb1 = jan1 + 31 * day;
        let mut closed_month = None;
        for day_index in 0..31 {
            let updates = aggregator
                .apply(
                    &monthly,
                    Timeframe::D1,
                    Timeframe::Months(1),
                    base_closed(jan1 + day_index * day, 100.0 + day_index as f64),
                )
                .expect("apply");
            for update in updates {
                if let BarUpdate::Closed(_, bar) = update {
                    closed_month = Some(bar);
                }
            }
        }
        let closed = closed_month.expect("January closes on day 31, not day 30");
        assert_eq!(closed.time(), jan1);
        assert_eq!(closed.volume(), 31.0);
        let forming = aggregator
            .apply(
                &monthly,
                Timeframe::D1,
                Timeframe::Months(1),
                base_forming(feb1, 200.0),
            )
            .expect("February forming");
        assert_eq!(forming.len(), 1);
        assert!(matches!(&forming[0], BarUpdate::Forming(_, bar) if bar.time() == feb1));
    }
}
