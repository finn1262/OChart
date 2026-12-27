use ochart_core::{BarError, BarUpdate, ClosedBar, FormingBar, SeriesKey, Time};
use ochart_sdk::{
    AdapterCapabilities, AdapterDescriptor, AdapterError, BarSink, DataAdapter, FetchRequest,
};

/// Default as-of cutoff used when a request has no end time: 2026-01-01T00:00:00Z.
pub const PLACEHOLDER_DEFAULT_END_TIME: Time = 1_767_225_600_000;

/// Maximum number of closed bars a single placeholder request may ask for.
///
/// Bounding requests keeps user input from turning into unbounded CPU and memory work: the
/// placeholder rejects larger limits with an explicit adapter error instead of looping forever.
pub const PLACEHOLDER_MAX_BARS: usize = 100_000;

const PLACEHOLDER_ID: &str = "placeholder";
const PLACEHOLDER_DISPLAY_NAME: &str = "Placeholder (synthetic demo data)";
const CLOSED_VOLATILITY: f64 = 0.006;
const FORMING_VOLATILITY: f64 = 0.003;

/// Deterministic synthetic data adapter for development, demos and tests; real venue
/// adapters per ADR 0004 arrive in M4.
///
/// The adapter produces a seeded pseudo-random walk derived only from the series key. It performs
/// no IO, uses no clock and never touches the network, so identical requests always produce
/// identical updates on every platform. Requests are capped at `PLACEHOLDER_MAX_BARS` bars.
/// The data is synthetic demo data, not market data.
#[derive(Debug)]
pub struct PlaceholderAdapter {
    descriptor: AdapterDescriptor,
}

impl PlaceholderAdapter {
    /// Creates the placeholder adapter.
    ///
    /// # Panics
    ///
    /// Panics only if the built-in static descriptor metadata becomes invalid, which is a
    /// programming error caught by unit tests.
    pub fn new() -> Self {
        let capabilities = AdapterCapabilities::new(true, true);
        let descriptor =
            AdapterDescriptor::new(PLACEHOLDER_ID, PLACEHOLDER_DISPLAY_NAME, capabilities)
                .expect("built-in placeholder descriptor is valid");
        Self { descriptor }
    }
}

impl Default for PlaceholderAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl DataAdapter for PlaceholderAdapter {
    fn descriptor(&self) -> &AdapterDescriptor {
        &self.descriptor
    }

    fn fetch(&self, request: &FetchRequest, sink: &mut dyn BarSink) -> Result<(), AdapterError> {
        let limit = request.limit();
        if limit > PLACEHOLDER_MAX_BARS {
            return Err(AdapterError::new(format!(
                "requested {limit} bars, but the placeholder adapter is limited to {PLACEHOLDER_MAX_BARS}"
            )));
        }
        if limit == 0 {
            return Ok(());
        }

        let series = request.series();
        let timeframe = series.timeframe();
        let Some(duration) = timeframe.duration_ms() else {
            return Err(AdapterError::new(
                "tick timeframes are not supported by the placeholder adapter",
            ));
        };
        let as_of = request.end_time().unwrap_or(PLACEHOLDER_DEFAULT_END_TIME);

        let forming_start = timeframe
            .bucket_start(as_of)
            .ok_or_else(|| AdapterError::new("end time is outside the supported bucket range"))?;
        let last_closed_start = forming_start.checked_sub(duration).ok_or_else(|| {
            AdapterError::new("end time is out of range for the selected timeframe")
        })?;

        let count = i64::try_from(limit)
            .map_err(|_| AdapterError::new("requested bar count is too large"))?;
        let span = (count - 1).checked_mul(duration).ok_or_else(|| {
            AdapterError::new("requested bar range overflows the supported time range")
        })?;
        let first_start = last_closed_start.checked_sub(span).ok_or_else(|| {
            AdapterError::new("requested bar range overflows the supported time range")
        })?;

        let seed = seed_for(series);
        let mut rng = SplitMix64::new(seed);
        let mut previous_close = 50.0 + (seed % 49_950) as f64;

        for index in 0..limit {
            let index = i64::try_from(index)
                .map_err(|_| AdapterError::new("requested bar count is too large"))?;
            let offset = index.checked_mul(duration).ok_or_else(|| {
                AdapterError::new("requested bar range overflows the supported time range")
            })?;
            let time = first_start.checked_add(offset).ok_or_else(|| {
                AdapterError::new("requested bar range overflows the supported time range")
            })?;
            let bar = next_closed(time, previous_close, &mut rng)?;
            previous_close = bar.close();
            sink.on_update(BarUpdate::Closed(series.clone(), bar));
        }

        let forming = next_forming(forming_start, previous_close, &mut rng)?;
        sink.on_update(BarUpdate::Forming(series.clone(), forming));
        Ok(())
    }
}

fn next_closed(time: Time, open: f64, rng: &mut SplitMix64) -> Result<ClosedBar, AdapterError> {
    let (high, low, close, volume) = next_values(open, rng, CLOSED_VOLATILITY, 1.0)?;
    ClosedBar::new(time, open, high, low, close, volume).map_err(bar_error)
}

fn next_forming(time: Time, open: f64, rng: &mut SplitMix64) -> Result<FormingBar, AdapterError> {
    let (high, low, close, volume) = next_values(open, rng, FORMING_VOLATILITY, 0.5)?;
    FormingBar::new(time, open, high, low, close, volume).map_err(bar_error)
}

fn next_values(
    open: f64,
    rng: &mut SplitMix64,
    volatility: f64,
    volume_scale: f64,
) -> Result<(f64, f64, f64, f64), AdapterError> {
    let drift = rng.next_signed_unit() * volatility;
    let close = open * (1.0 + drift);
    if !close.is_finite() || close <= 0.0 {
        return Err(AdapterError::new(
            "synthetic price left the supported finite range",
        ));
    }

    let body_high = open.max(close);
    let body_low = open.min(close);
    let high = body_high * (1.0 + rng.next_unit() * volatility * 0.5);
    let low = body_low * (1.0 - rng.next_unit() * volatility * 0.5);
    if !high.is_finite() || !low.is_finite() || low <= 0.0 {
        return Err(AdapterError::new(
            "synthetic price range left the supported finite range",
        ));
    }

    let volume = (100.0 + rng.next_unit() * 900.0) * volume_scale;
    if !volume.is_finite() {
        return Err(AdapterError::new(
            "synthetic volume left the supported finite range",
        ));
    }
    Ok((high, low, close, volume))
}

fn bar_error(error: BarError) -> AdapterError {
    AdapterError::new(format!("placeholder generated an invalid bar: {error}"))
}

fn seed_for(series: &SeriesKey) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = FNV_OFFSET_BASIS;
    let code = series.timeframe().code();
    for part in [series.venue(), series.symbol(), code.as_str()] {
        for byte in part.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
        hash ^= 0xff;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.state;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }

    fn next_unit(&mut self) -> f64 {
        const SCALE: f64 = 1.0 / ((1u64 << 53) as f64);
        ((self.next_u64() >> 11) as f64) * SCALE
    }

    fn next_signed_unit(&mut self) -> f64 {
        self.next_unit() * 2.0 - 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochart_core::Timeframe;
    use ochart_sdk::DATA_ADAPTER_CONTRACT_VERSION;

    #[derive(Default)]
    struct RecordingSink {
        updates: Vec<BarUpdate>,
    }

    impl BarSink for RecordingSink {
        fn on_update(&mut self, update: BarUpdate) {
            self.updates.push(update);
        }
    }

    fn series(symbol: &str, timeframe: Timeframe) -> SeriesKey {
        SeriesKey::new("DEMO", symbol, timeframe).expect("valid test series")
    }

    fn collect(adapter: &PlaceholderAdapter, request: &FetchRequest) -> Vec<BarUpdate> {
        let mut sink = RecordingSink::default();
        adapter
            .fetch(request, &mut sink)
            .expect("placeholder fetch succeeds");
        sink.updates
    }

    #[test]
    fn descriptor_identifies_the_placeholder_source() {
        let adapter = PlaceholderAdapter::new();
        let descriptor = adapter.descriptor();
        assert_eq!(descriptor.id(), "placeholder");
        assert_eq!(descriptor.contract_version(), DATA_ADAPTER_CONTRACT_VERSION);
        assert!(descriptor.capabilities().supports_history());
        assert!(descriptor.capabilities().supports_forming_updates());
        assert!(descriptor.display_name().contains("Placeholder"));
    }

    #[test]
    fn fetch_emits_closed_history_then_one_forming_bar() {
        let adapter = PlaceholderAdapter::new();
        let key = series("BTCUSD", Timeframe::M1);
        let request = FetchRequest::new(key.clone(), 5);
        let updates = collect(&adapter, &request);

        assert_eq!(updates.len(), 6);
        assert!(updates[..5].iter().all(|update| !update.is_forming()));
        assert!(updates[5].is_forming());
        assert!(updates.iter().all(|update| update.series() == &key));

        let duration = Timeframe::M1.duration_ms().expect("minute");
        let expected_forming_start = Timeframe::M1
            .bucket_start(PLACEHOLDER_DEFAULT_END_TIME)
            .expect("default end time buckets");
        let mut expected_start = expected_forming_start - 5 * duration;
        for update in &updates[..5] {
            let BarUpdate::Closed(_, bar) = update else {
                unreachable!("first five updates are closed");
            };
            assert_eq!(bar.time(), expected_start);
            expected_start += duration;
        }
        let BarUpdate::Forming(_, forming) = updates[5] else {
            unreachable!("last update is forming");
        };
        assert_eq!(forming.time(), expected_forming_start);
    }

    #[test]
    fn same_request_is_deterministic_across_calls() {
        let adapter = PlaceholderAdapter::new();
        let request = FetchRequest::new(series("BTCUSD", Timeframe::M15), 20);
        assert_eq!(collect(&adapter, &request), collect(&adapter, &request));
    }

    #[test]
    fn different_symbols_produce_different_series() {
        let adapter = PlaceholderAdapter::new();
        let first = collect(
            &adapter,
            &FetchRequest::new(series("BTCUSD", Timeframe::M1), 3),
        );
        let second = collect(
            &adapter,
            &FetchRequest::new(series("ETHUSD", Timeframe::M1), 3),
        );
        assert_ne!(first, second);
    }

    #[test]
    fn generated_bars_respect_ohlcv_invariants_and_timeframes() {
        let adapter = PlaceholderAdapter::new();
        for timeframe in Timeframe::ALL {
            let request = FetchRequest::new(series("BTCUSD", timeframe), 12);
            let updates = collect(&adapter, &request);
            let duration = timeframe.duration_ms().expect("time timeframe");
            let mut previous_time: Option<Time> = None;
            for update in updates {
                let (time, open, high, low, close, volume) = match update {
                    BarUpdate::Closed(_, bar) => (
                        bar.time(),
                        bar.open(),
                        bar.high(),
                        bar.low(),
                        bar.close(),
                        bar.volume(),
                    ),
                    BarUpdate::Forming(_, bar) => (
                        bar.time(),
                        bar.open(),
                        bar.high(),
                        bar.low(),
                        bar.close(),
                        bar.volume(),
                    ),
                };
                assert_eq!(
                    timeframe.bucket_start(time),
                    Some(time),
                    "bar start is bucket aligned"
                );
                if let Some(previous) = previous_time {
                    assert_eq!(
                        time,
                        previous + duration,
                        "bars advance by exactly one timeframe"
                    );
                }
                previous_time = Some(time);
                assert!(
                    open.is_finite() && high.is_finite() && low.is_finite() && close.is_finite()
                );
                assert!(volume.is_finite() && volume >= 0.0);
                assert!(high >= low && high >= open && high >= close);
                assert!(low <= open && low <= close);
            }
        }
    }

    #[test]
    fn closed_bars_finish_at_or_before_the_cutoff_and_forming_matches_its_bucket() {
        let adapter = PlaceholderAdapter::new();
        let key = series("BTCUSD", Timeframe::H1);
        let as_of = PLACEHOLDER_DEFAULT_END_TIME + 30 * 60_000;
        let request = FetchRequest::new(key, 2).with_end_time(as_of);
        let updates = collect(&adapter, &request);

        let duration = Timeframe::H1.duration_ms().expect("hour");
        let BarUpdate::Closed(_, first) = &updates[0] else {
            unreachable!("first update is closed");
        };
        let BarUpdate::Closed(_, second) = &updates[1] else {
            unreachable!("second update is closed");
        };
        let BarUpdate::Forming(_, forming) = &updates[2] else {
            unreachable!("third update is forming");
        };
        assert!(first.time() + duration <= as_of);
        assert!(second.time() + duration <= as_of);
        assert_eq!(second.time(), PLACEHOLDER_DEFAULT_END_TIME - duration);
        assert_eq!(forming.time(), PLACEHOLDER_DEFAULT_END_TIME);
        assert_eq!(forming.open(), second.close());
    }

    #[test]
    fn zero_limit_emits_nothing() {
        let adapter = PlaceholderAdapter::new();
        let request = FetchRequest::new(series("BTCUSD", Timeframe::M1), 0);
        assert!(collect(&adapter, &request).is_empty());
    }

    #[test]
    fn extreme_cutoff_returns_an_adapter_error() {
        let adapter = PlaceholderAdapter::new();
        let request =
            FetchRequest::new(series("BTCUSD", Timeframe::M1), 1).with_end_time(Time::MIN);
        let mut sink = RecordingSink::default();
        let error = adapter
            .fetch(&request, &mut sink)
            .expect_err("cutoff is unrepresentable");
        assert!(error.message().contains("end time"));
        assert!(sink.updates.is_empty());
    }

    #[test]
    fn requests_above_the_bar_limit_are_rejected() {
        let adapter = PlaceholderAdapter::new();
        let request = FetchRequest::new(series("BTCUSD", Timeframe::M1), PLACEHOLDER_MAX_BARS + 1);
        let mut sink = RecordingSink::default();
        let error = adapter
            .fetch(&request, &mut sink)
            .expect_err("oversized request is rejected");
        assert!(error.message().contains("limited to 100000"));
        assert!(sink.updates.is_empty());
    }
}
