//! Deterministic synthetic demo data generator.
//!
//! The generator is seeded only from the series key (venue, symbol and timeframe), performs no
//! IO, reads no clock and uses no network or random device, so identical arguments always produce
//! identical bars on every platform and in every process. The data is synthetic demo data, not
//! market data.

use ochart_core::{ClosedBar, FormingBar, SeriesKey, Time};

/// Maximum number of closed bars [`demo_bars`] will generate in one call.
pub const DEMO_MAX_BARS: usize = 1_000_000;

const CLOSED_VOLATILITY: f64 = 0.006;
const FORMING_VOLATILITY: f64 = 0.003;
const FORMING_SALT: u64 = 0x9e37_79b9_7f4a_7c15;

/// Generates `count` deterministic synthetic closed bars ending immediately before the bucket
/// that contains `end_time`.
///
/// The bars are aligned to `key.timeframe()` buckets (UTC epoch-aligned), contiguous, and the
/// last bar opens one timeframe before `end_time`'s bucket. `count` is clamped to
/// [`DEMO_MAX_BARS`]; bars that would fall outside the representable time range are omitted, so
/// the result may be shorter than requested for extreme `end_time` values near `i64::MIN`.
pub fn demo_bars(key: &SeriesKey, count: usize, end_time: Time) -> Vec<ClosedBar> {
    let count = count.min(DEMO_MAX_BARS);
    if count == 0 {
        return Vec::new();
    }
    let timeframe = key.timeframe();
    let Some(duration) = timeframe.duration_ms() else {
        return Vec::new();
    };
    let Some(forming_bucket) = timeframe.bucket_start(end_time) else {
        return Vec::new();
    };
    let Some(last_closed_open) = forming_bucket.checked_sub(duration) else {
        return Vec::new();
    };
    // Clamp the count to what fits between i64::MIN and last_closed_open without underflow.
    let available =
        (i128::from(last_closed_open) - i128::from(i64::MIN)) / i128::from(duration) + 1;
    let requested = i128::try_from(count).unwrap_or(i128::MAX);
    let count = usize::try_from(available.min(requested)).unwrap_or(0);
    if count == 0 {
        return Vec::new();
    }
    let span = i128::try_from(count - 1).unwrap_or(i128::MAX) * i128::from(duration);
    let Ok(first_open) = i64::try_from(i128::from(last_closed_open) - span) else {
        return Vec::new();
    };

    let seed = seed_for(key, 0);
    let mut rng = SplitMix64::new(seed);
    let mut previous_close = 50.0 + (seed % 49_950) as f64;
    let mut bars = Vec::with_capacity(count);
    for index in 0..count {
        let Some(offset) = i64::try_from(index)
            .ok()
            .and_then(|index| index.checked_mul(duration))
        else {
            break;
        };
        let Some(time) = first_open.checked_add(offset) else {
            break;
        };
        let Some(bar) = next_bar(time, previous_close, &mut rng, CLOSED_VOLATILITY, 1.0) else {
            break;
        };
        previous_close = bar.close();
        bars.push(bar);
    }
    bars
}

/// Generates the deterministic synthetic forming bar for the bucket that contains `end_time`.
///
/// Returns `None` only when `end_time` cannot be bucketed for the series timeframe (extreme
/// values near `i64::MIN`).
pub fn demo_forming(key: &SeriesKey, end_time: Time) -> Option<FormingBar> {
    let timeframe = key.timeframe();
    let bucket = timeframe.bucket_start(end_time)?;
    let seed = seed_for(key, FORMING_SALT);
    let mut rng = SplitMix64::new(seed);
    let open = 50.0 + (seed % 49_950) as f64;
    next_forming(bucket, open, &mut rng)
}

fn next_bar(
    time: Time,
    open: f64,
    rng: &mut SplitMix64,
    volatility: f64,
    volume_scale: f64,
) -> Option<ClosedBar> {
    let (high, low, close, volume) = next_values(open, rng, volatility, volume_scale)?;
    ClosedBar::new(time, open, high, low, close, volume).ok()
}

fn next_forming(time: Time, open: f64, rng: &mut SplitMix64) -> Option<FormingBar> {
    let (high, low, close, volume) = next_values(open, rng, FORMING_VOLATILITY, 0.5)?;
    FormingBar::new(time, open, high, low, close, volume).ok()
}

fn next_values(
    open: f64,
    rng: &mut SplitMix64,
    volatility: f64,
    volume_scale: f64,
) -> Option<(f64, f64, f64, f64)> {
    let drift = rng.next_signed_unit() * volatility;
    let close = open * (1.0 + drift);
    if !close.is_finite() || close <= 0.0 {
        return None;
    }
    let body_high = open.max(close);
    let body_low = open.min(close);
    let high = body_high * (1.0 + rng.next_unit() * volatility * 0.5);
    let low = body_low * (1.0 - rng.next_unit() * volatility * 0.5);
    if !high.is_finite() || !low.is_finite() || low <= 0.0 {
        return None;
    }
    let volume = (100.0 + rng.next_unit() * 900.0) * volume_scale;
    if !volume.is_finite() {
        return None;
    }
    Some((high, low, close, volume))
}

fn seed_for(key: &SeriesKey, salt: u64) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = FNV_OFFSET_BASIS ^ salt;
    let code = key.timeframe().code();
    for part in [key.venue(), key.symbol(), code.as_str()] {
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
    use ochart_core::Timeframe;

    use super::*;

    const EPOCH_2026: Time = 1_767_225_600_000;

    fn key(symbol: &str, timeframe: Timeframe) -> SeriesKey {
        SeriesKey::new("DEMO", symbol, timeframe).expect("valid key")
    }

    fn assert_valid_bar(bar: &ClosedBar, timeframe: Timeframe, previous_time: Option<Time>) {
        assert_eq!(timeframe.bucket_start(bar.time()), Some(bar.time()));
        if let Some(previous) = previous_time {
            assert_eq!(
                bar.time(),
                previous + timeframe.duration_ms().expect("time timeframe")
            );
        }
        assert!(bar.open().is_finite() && bar.high().is_finite());
        assert!(bar.low().is_finite() && bar.close().is_finite());
        assert!(bar.volume().is_finite() && bar.volume() >= 0.0);
        assert!(bar.high() >= bar.low());
        assert!(bar.high() >= bar.open() && bar.high() >= bar.close());
        assert!(bar.low() <= bar.open() && bar.low() <= bar.close());
    }

    #[test]
    fn demo_bars_are_deterministic() {
        let series = key("BTCUSD", Timeframe::M1);
        let first = demo_bars(&series, 50, EPOCH_2026 + 30_000);
        let second = demo_bars(&series, 50, EPOCH_2026 + 30_000);
        assert_eq!(first, second);
        assert_eq!(first.len(), 50);
    }

    #[test]
    fn demo_bars_end_before_the_bucket_containing_end_time() {
        for timeframe in Timeframe::ALL {
            let series = key("BTCUSD", timeframe);
            let duration = timeframe.duration_ms().expect("time timeframe");
            let end_time = EPOCH_2026 + duration / 2;
            let bars = demo_bars(&series, 12, end_time);
            assert_eq!(bars.len(), 12);
            let forming_bucket = timeframe.bucket_start(end_time).expect("bucket");
            assert_eq!(bars.last().expect("bar").time(), forming_bucket - duration);
            assert!(bars.last().expect("bar").time() + duration <= end_time);
            let mut previous: Option<Time> = None;
            for bar in &bars {
                assert_valid_bar(bar, timeframe, previous);
                previous = Some(bar.time());
            }
            assert!(
                bars.windows(2)
                    .all(|pair| pair[0].close() == pair[1].open())
            );
        }
    }

    #[test]
    fn zero_count_yields_no_bars() {
        let series = key("BTCUSD", Timeframe::H1);
        assert!(demo_bars(&series, 0, EPOCH_2026).is_empty());
    }

    #[test]
    fn keys_and_timeframes_produce_distinct_series() {
        let btc = demo_bars(&key("BTCUSD", Timeframe::M1), 20, EPOCH_2026);
        let eth = demo_bars(&key("ETHUSD", Timeframe::M1), 20, EPOCH_2026);
        assert_ne!(btc, eth);
        let btc_h1 = demo_bars(&key("BTCUSD", Timeframe::H1), 20, EPOCH_2026);
        assert_ne!(btc[0].close(), btc_h1[0].close());
    }

    #[test]
    fn count_is_clamped_to_the_maximum() {
        let series = key("BTCUSD", Timeframe::W1);
        // A huge count must not allocate or loop unbounded; the clamp applies before generation.
        let bars = demo_bars(&series, usize::MAX, EPOCH_2026);
        // Near the epoch only a bounded number of weekly bars fit above i64::MIN.
        let available = (i128::from(EPOCH_2026 - 7 * 86_400_000) - i128::from(i64::MIN))
            / i128::from(Timeframe::W1.duration_ms().expect("week"))
            + 1;
        let expected = usize::try_from(available.min(DEMO_MAX_BARS as i128)).expect("fits");
        assert_eq!(bars.len(), expected);
        assert!(bars.len() <= DEMO_MAX_BARS);
    }

    #[test]
    fn extreme_end_times_never_panic() {
        for end_time in [Time::MIN, Time::MIN + 1, Time::MAX, 0, -1] {
            for timeframe in Timeframe::ALL {
                let series = key("BTCUSD", timeframe);
                let bars = demo_bars(&series, 5, end_time);
                assert!(bars.len() <= 5);
                let mut previous = None;
                for bar in &bars {
                    assert_valid_bar(bar, timeframe, previous);
                    previous = Some(bar.time());
                }
                let forming = demo_forming(&series, end_time);
                if let Some(forming) = forming {
                    assert_eq!(timeframe.bucket_start(forming.time()), Some(forming.time()));
                    assert!(forming.high() >= forming.low());
                    assert!(forming.high() >= forming.open() && forming.high() >= forming.close());
                    assert!(forming.low() <= forming.open() && forming.low() <= forming.close());
                    assert!(forming.volume() >= 0.0);
                }
            }
        }
    }

    #[test]
    fn demo_forming_is_deterministic_and_bucket_aligned() {
        for timeframe in Timeframe::ALL {
            let series = key("ETHUSD", timeframe);
            let end_time = EPOCH_2026 + timeframe.duration_ms().expect("time timeframe") * 3 + 17;
            let first = demo_forming(&series, end_time).expect("forming");
            let second = demo_forming(&series, end_time).expect("forming");
            assert_eq!(first, second);
            assert_eq!(
                first.time(),
                timeframe.bucket_start(end_time).expect("bucket")
            );
        }
        let series = key("ETHUSD", Timeframe::M1);
        let at_bucket_start = demo_forming(&series, EPOCH_2026).expect("forming");
        let mid_bucket = demo_forming(&series, EPOCH_2026 + 45_000).expect("forming");
        assert_eq!(at_bucket_start, mid_bucket);
        assert_eq!(
            demo_forming(&series, EPOCH_2026 + 60_000)
                .expect("forming")
                .time(),
            EPOCH_2026 + 60_000
        );
    }
}
