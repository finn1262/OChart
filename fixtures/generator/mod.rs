//! Deterministic synthetic OHLCV fixture generator shared by `cargo xtask fixtures` and the
//! benchmark harness under `bench/`.
//!
//! The module is pure `std`, contains no `unsafe` code and never reads real market data. The same
//! source file is compiled into `xtask` (through `#[path]`) and into the standalone bench harness,
//! so fixture bytes and benchmark inputs come from one implementation.
//!
//! # Determinism
//!
//! Bars come from a [`SplitMix64`] PRNG with one fixed seed per fixture. Prices are computed with
//! plain IEEE-754 addition, multiplication and division (no transcendental functions) and rounded
//! to fixed-point ticks, so CSV output is byte-identical for a given generator version. Changing
//! the algorithm requires bumping [`GENERATOR_VERSION`], regenerating the committed fixture through
//! `cargo xtask fixtures` and updating the digests recorded in `fixtures/README.md`.
//!
//! # Data invariants
//!
//! Every generated bar set passes [`validate_bars`]: timestamps are strictly increasing and aligned
//! to the 1m grid, prices are positive and finite, volume is finite and non-negative, and
//! `high`/`low` bracket `open` and `close`. Bars are synthetic only: the instrument is fictional,
//! the walk is mean-reverting around 100.0000 and no venue data is involved.

#![forbid(unsafe_code)]

use std::fmt;
use std::io::{self, Write};

/// Version of the fixture generator algorithm.
pub const GENERATOR_VERSION: u32 = 1;

/// Bar interval of every generated fixture, in milliseconds (one minute).
pub const STEP_MS: i64 = 60_000;

/// Open time of the first bar: 2026-01-01T00:00:00Z as UTC epoch milliseconds.
pub const START_TIME_MS: i64 = 1_767_225_600_000;

/// Fixed-point scale for prices: one tick is 0.0001.
pub const PRICE_SCALE: i64 = 10_000;

/// Fixed-point scale for volume: one tick is 0.01.
pub const VOLUME_SCALE: i64 = 100;

/// Header line of every fixture CSV file (without the trailing newline).
pub const CSV_HEADER: &str = "time,open,high,low,close,volume";

/// Anchor price of the synthetic instrument in price ticks (`100.0000`).
const ANCHOR_TICKS: i64 = 100 * PRICE_SCALE;
/// Standard deviation of the triangular per-bar return noise (0.15%).
const SIGMA: f64 = 0.0015;
/// Mean-reversion pull per bar towards the anchor price.
const PULL: f64 = 0.0006;
/// Baseline volume in whole units.
const BASE_VOLUME: f64 = 1_000.0;
/// Decimal places of prices in fixture CSV files.
const PRICE_DECIMALS: u32 = 4;
/// Decimal places of volume in fixture CSV files.
const VOLUME_DECIMALS: u32 = 2;
/// Defensive upper bound for prices in ticks (10,000.0000); the walk never gets close.
const MAX_PRICE_TICKS: i64 = 10_000 * PRICE_SCALE;
/// FNV-1a 64-bit offset basis.
const FNV_OFFSET: u64 = 0xCBF2_9CE4_8422_2325;
/// FNV-1a 64-bit prime.
const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;
/// SplitMix64 pseudo-random number generator (Steele, Lea and Flood, 2014).
#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    /// Creates a generator with the given initial state.
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Returns the next 64-bit output and advances the state.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Returns a uniform value in `[0, 1)` built from the top 53 output bits.
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
    }
}

/// One deterministic synthetic fixture set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixtureSpec {
    /// Stable short name, for example `synthetic-1m-10k`.
    pub name: &'static str,
    /// CSV file name inside `fixtures/data/` (committed) or `fixtures/generated/` (ignored).
    pub file_name: &'static str,
    /// Number of 1m bars.
    pub bars: usize,
    /// Fixed PRNG seed; equals the bar count for every built-in fixture.
    pub seed: u64,
}

/// Small fixture committed under `fixtures/data/` (stays well under 1 MB).
pub const COMMITTED_FIXTURE: FixtureSpec = FixtureSpec {
    name: "synthetic-1m-1k",
    file_name: "synthetic-1m-1k.csv",
    bars: 1_000,
    seed: 1_000,
};

/// Fixtures generated into the gitignored `fixtures/generated/` directory and used by the bench.
pub const GENERATED_FIXTURES: [FixtureSpec; 3] = [
    FixtureSpec {
        name: "synthetic-1m-10k",
        file_name: "synthetic-1m-10k.csv",
        bars: 10_000,
        seed: 10_000,
    },
    FixtureSpec {
        name: "synthetic-1m-100k",
        file_name: "synthetic-1m-100k.csv",
        bars: 100_000,
        seed: 100_000,
    },
    FixtureSpec {
        name: "synthetic-1m-1m",
        file_name: "synthetic-1m-1m.csv",
        bars: 1_000_000,
        seed: 1_000_000,
    },
];

/// Every built-in fixture spec: the committed small fixture first, then the generated sets.
pub const ALL_FIXTURES: [FixtureSpec; 4] = [
    COMMITTED_FIXTURE,
    GENERATED_FIXTURES[0],
    GENERATED_FIXTURES[1],
    GENERATED_FIXTURES[2],
];

/// One synthetic closed OHLCV bar stored as exact fixed-point integers.
///
/// `open`, `high`, `low` and `close` are prices in units of 0.0001 (1e-4); `volume` is in units of
/// 0.01. Integer ticks keep CSV output and round-trips byte-stable across platforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntheticBar {
    /// Bar open time in UTC epoch milliseconds.
    pub time: i64,
    /// Open price in 1e-4 price ticks.
    pub open: i64,
    /// High price in 1e-4 price ticks.
    pub high: i64,
    /// Low price in 1e-4 price ticks.
    pub low: i64,
    /// Close price in 1e-4 price ticks.
    pub close: i64,
    /// Volume in 1e-2 units.
    pub volume: i64,
}

/// Specific invariant violated by a synthetic bar set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationReason {
    /// A timestamp was not strictly greater than the previous one.
    NonIncreasingTime,
    /// A timestamp was not aligned to the 1m grid (`time % STEP_MS != 0`).
    TimeNotAlignedToMinute,
    /// An OHLC value or the volume was not finite as `f64`.
    NonFinite,
    /// An open, high, low or close price was zero or negative.
    NonPositivePrice,
    /// Volume was negative.
    NegativeVolume,
    /// High/low did not bracket open and close, or high was below low.
    InconsistentRange,
}

impl fmt::Display for ValidationReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NonIncreasingTime => "timestamp is not strictly increasing",
            Self::TimeNotAlignedToMinute => "timestamp is not aligned to the 1m grid",
            Self::NonFinite => "value is not finite",
            Self::NonPositivePrice => "price is zero or negative",
            Self::NegativeVolume => "volume is negative",
            Self::InconsistentRange => "high/low range does not bracket open and close",
        })
    }
}

/// Validation failure with the index of the offending bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValidationError {
    index: usize,
    reason: ValidationReason,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "bar {}: {}", self.index, self.reason)
    }
}

impl std::error::Error for ValidationError {}

/// Parse failure for fixture CSV input, with the 1-based line number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvError {
    line: usize,
    message: String,
}

impl CsvError {
    fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for CsvError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for CsvError {}

/// Validates synthetic bars: strictly increasing minute-aligned timestamps, finite positive
/// prices, finite non-negative volume and OHLC ranges that bracket open and close.
pub fn validate_bars(bars: &[SyntheticBar]) -> Result<(), ValidationError> {
    let price_scale = PRICE_SCALE as f64;
    let volume_scale = VOLUME_SCALE as f64;
    let mut previous_time: Option<i64> = None;
    for (index, bar) in bars.iter().enumerate() {
        let fail = |reason: ValidationReason| Err(ValidationError { index, reason });
        if let Some(previous) = previous_time
            && bar.time <= previous
        {
            return fail(ValidationReason::NonIncreasingTime);
        }
        if bar.time.rem_euclid(STEP_MS) != 0 {
            return fail(ValidationReason::TimeNotAlignedToMinute);
        }
        previous_time = Some(bar.time);
        for ticks in [bar.open, bar.high, bar.low, bar.close] {
            if !(ticks as f64 / price_scale).is_finite() {
                return fail(ValidationReason::NonFinite);
            }
            if ticks <= 0 {
                return fail(ValidationReason::NonPositivePrice);
            }
        }
        if !(bar.volume as f64 / volume_scale).is_finite() {
            return fail(ValidationReason::NonFinite);
        }
        if bar.volume < 0 {
            return fail(ValidationReason::NegativeVolume);
        }
        if bar.high < bar.low
            || bar.high < bar.open
            || bar.high < bar.close
            || bar.low > bar.open
            || bar.low > bar.close
        {
            return fail(ValidationReason::InconsistentRange);
        }
    }
    Ok(())
}

/// Generates `bars` synthetic closed 1m bars for `seed`.
///
/// The first bar opens at [`START_TIME_MS`], every bar opens at the previous close and the price
/// follows a mean-reverting random walk around 100.0000 with per-bar wicks and volume. Every bar
/// has at least one price tick of upper and lower wick. The output always satisfies
/// [`validate_bars`].
pub fn generate_bars(bars: usize, seed: u64) -> Vec<SyntheticBar> {
    let mut rng = SplitMix64::new(seed);
    let mut result = Vec::with_capacity(bars);
    let anchor = ANCHOR_TICKS as f64 / PRICE_SCALE as f64;
    let price_scale = PRICE_SCALE as f64;
    let volume_scale = VOLUME_SCALE as f64;
    let mut previous_close = ANCHOR_TICKS;
    for index in 0..bars {
        let time = START_TIME_MS + index as i64 * STEP_MS;
        let open_ticks = previous_close;
        let open_price = open_ticks as f64 / price_scale;

        // Triangular noise in [-3, 3] with unit variance; plain arithmetic only, so results are
        // reproducible without depending on libm implementations.
        let noise = (rng.next_f64() + rng.next_f64() + rng.next_f64() - 1.5) * 2.0;
        let pull = PULL * (anchor - open_price) / anchor;
        let close_price = open_price * (1.0 + SIGMA * noise + pull);
        let close_ticks = ((close_price * price_scale).round() as i64).clamp(1, MAX_PRICE_TICKS);

        let upper = open_ticks.max(close_ticks);
        let lower = open_ticks.min(close_ticks);
        let wick_scale = (open_price * SIGMA * price_scale).max(1.0);
        let wick_up = ((rng.next_f64() * wick_scale).round() as i64).max(1);
        let wick_down = ((rng.next_f64() * wick_scale).round() as i64).max(1);

        let volume_noise = (rng.next_f64() + rng.next_f64() - 1.0) * 2.0;
        let volume = BASE_VOLUME * (1.0 + 0.35 * volume_noise + 0.25 * noise.abs()).max(0.05);
        let volume_ticks = ((volume * volume_scale).round() as i64).max(1);

        result.push(SyntheticBar {
            time,
            open: open_ticks,
            high: upper.saturating_add(wick_up),
            low: lower.saturating_sub(wick_down).max(1),
            close: close_ticks,
            volume: volume_ticks,
        });
        previous_close = close_ticks;
    }
    result
}

fn push_u64(buffer: &mut Vec<u8>, mut value: u64) {
    if value == 0 {
        buffer.push(b'0');
        return;
    }
    let mut digits = [0u8; 20];
    let mut length = 0;
    while value > 0 {
        digits[length] = b'0' + (value % 10) as u8;
        value /= 10;
        length += 1;
    }
    while length > 0 {
        length -= 1;
        buffer.push(digits[length]);
    }
}

fn push_i64(buffer: &mut Vec<u8>, value: i64) {
    if value < 0 {
        buffer.push(b'-');
    }
    push_u64(buffer, value.unsigned_abs());
}

fn push_fixed(buffer: &mut Vec<u8>, value: i64, decimals: u32) {
    let scale = 10_u64.pow(decimals);
    if value < 0 {
        buffer.push(b'-');
    }
    let magnitude = value.unsigned_abs();
    push_u64(buffer, magnitude / scale);
    buffer.push(b'.');
    let mut fraction = magnitude % scale;
    let mut divisor = scale / 10;
    while divisor > 0 {
        buffer.push(b'0' + (fraction / divisor) as u8);
        fraction %= divisor;
        divisor /= 10;
    }
}

fn push_bar_csv(buffer: &mut Vec<u8>, bar: &SyntheticBar) {
    push_i64(buffer, bar.time);
    buffer.push(b',');
    push_fixed(buffer, bar.open, PRICE_DECIMALS);
    buffer.push(b',');
    push_fixed(buffer, bar.high, PRICE_DECIMALS);
    buffer.push(b',');
    push_fixed(buffer, bar.low, PRICE_DECIMALS);
    buffer.push(b',');
    push_fixed(buffer, bar.close, PRICE_DECIMALS);
    buffer.push(b',');
    push_fixed(buffer, bar.volume, VOLUME_DECIMALS);
    buffer.push(b'\n');
}

/// Writes `bars` as fixture CSV (header plus one bar per line, LF line endings) to `writer`.
///
/// Prices use exactly 4 decimals and volume uses exactly 2 decimals; lines are emitted in 64 KiB
/// chunks so large fixtures do not allocate one buffer per row.
pub fn write_csv<W: Write>(bars: &[SyntheticBar], writer: &mut W) -> io::Result<()> {
    const FLUSH_THRESHOLD: usize = 64 * 1024;
    writer.write_all(CSV_HEADER.as_bytes())?;
    writer.write_all(b"\n")?;
    let mut chunk = Vec::with_capacity(FLUSH_THRESHOLD + 128);
    for bar in bars {
        push_bar_csv(&mut chunk, bar);
        if chunk.len() >= FLUSH_THRESHOLD {
            writer.write_all(&chunk)?;
            chunk.clear();
        }
    }
    if !chunk.is_empty() {
        writer.write_all(&chunk)?;
    }
    Ok(())
}

fn parse_fixed(field: &str, decimals: u32) -> Option<i64> {
    let (whole, fraction) = field.split_once('.')?;
    if whole.is_empty()
        || fraction.len() != decimals as usize
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let whole: i64 = whole.parse().ok()?;
    let fraction: i64 = fraction.parse().ok()?;
    whole
        .checked_mul(10_i64.pow(decimals))?
        .checked_add(fraction)
}

fn missing_field(line: usize, name: &str) -> CsvError {
    CsvError::new(line, format!("missing field '{name}'"))
}

fn parse_time_field(line: usize, field: &str) -> Result<i64, CsvError> {
    field
        .parse::<i64>()
        .map_err(|_| CsvError::new(line, format!("invalid integer in field 'time': '{field}'")))
}

fn parse_price_field(line: usize, name: &str, field: &str) -> Result<i64, CsvError> {
    parse_fixed(field, PRICE_DECIMALS).ok_or_else(|| {
        CsvError::new(
            line,
            format!(
                "invalid price in field '{name}': '{field}' (expected {PRICE_DECIMALS} decimals)"
            ),
        )
    })
}

fn parse_volume_field(line: usize, field: &str) -> Result<i64, CsvError> {
    parse_fixed(field, VOLUME_DECIMALS).ok_or_else(|| {
        CsvError::new(
            line,
            format!("invalid volume: '{field}' (expected {VOLUME_DECIMALS} decimals)"),
        )
    })
}

/// Parses fixture CSV text produced by [`write_csv`] into synthetic bars.
///
/// Structural errors (wrong header, wrong field count, malformed numbers or decimal places) are
/// reported with the 1-based line number. Invariants are checked separately by [`validate_bars`].
/// LF and CRLF line endings are accepted; a trailing newline is optional.
pub fn parse_csv(input: &[u8]) -> Result<Vec<SyntheticBar>, CsvError> {
    let text =
        std::str::from_utf8(input).map_err(|_| CsvError::new(1, "input is not valid UTF-8"))?;
    let text = text.strip_suffix('\n').unwrap_or(text);
    let text = text.strip_suffix('\r').unwrap_or(text);
    let mut lines = text.split('\n');
    let header = lines
        .next()
        .ok_or_else(|| CsvError::new(1, "missing CSV header"))?;
    let header = header.strip_suffix('\r').unwrap_or(header);
    if header != CSV_HEADER {
        return Err(CsvError::new(
            1,
            format!("expected header '{CSV_HEADER}', found '{header}'"),
        ));
    }

    let mut bars = Vec::with_capacity(input.len() / 56);
    for (offset, raw_line) in lines.enumerate() {
        let line_number = offset + 2;
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let mut fields = line.split(',');
        let time_field = fields
            .next()
            .ok_or_else(|| missing_field(line_number, "time"))?;
        let open_field = fields
            .next()
            .ok_or_else(|| missing_field(line_number, "open"))?;
        let high_field = fields
            .next()
            .ok_or_else(|| missing_field(line_number, "high"))?;
        let low_field = fields
            .next()
            .ok_or_else(|| missing_field(line_number, "low"))?;
        let close_field = fields
            .next()
            .ok_or_else(|| missing_field(line_number, "close"))?;
        let volume_field = fields
            .next()
            .ok_or_else(|| missing_field(line_number, "volume"))?;
        if fields.next().is_some() {
            return Err(CsvError::new(line_number, "expected 6 fields, found more"));
        }
        bars.push(SyntheticBar {
            time: parse_time_field(line_number, time_field)?,
            open: parse_price_field(line_number, "open", open_field)?,
            high: parse_price_field(line_number, "high", high_field)?,
            low: parse_price_field(line_number, "low", low_field)?,
            close: parse_price_field(line_number, "close", close_field)?,
            volume: parse_volume_field(line_number, volume_field)?,
        });
    }
    Ok(bars)
}

/// Computes the FNV-1a 64-bit digest of `bytes` (used to fingerprint fixture CSV output).
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = FNV_OFFSET;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// A [`Write`] adapter that forwards bytes while computing their FNV-1a 64-bit digest and count.
#[derive(Debug)]
pub struct DigestWriter<W: Write> {
    inner: W,
    hash: u64,
    bytes: u64,
}

impl<W: Write> DigestWriter<W> {
    /// Wraps `inner`.
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            hash: FNV_OFFSET,
            bytes: 0,
        }
    }

    /// FNV-1a 64-bit digest of all bytes written so far.
    pub fn digest(&self) -> u64 {
        self.hash
    }

    /// Number of bytes written so far.
    pub fn bytes_written(&self) -> u64 {
        self.bytes
    }
}

impl<W: Write> Write for DigestWriter<W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buffer)?;
        for &byte in &buffer[..written] {
            self.hash ^= u64::from(byte);
            self.hash = self.hash.wrapping_mul(FNV_PRIME);
        }
        self.bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_bars() -> Vec<SyntheticBar> {
        vec![
            SyntheticBar {
                time: START_TIME_MS,
                open: 1_000_000,
                high: 1_001_200,
                low: 999_100,
                close: 1_000_500,
                volume: 120_345,
            },
            SyntheticBar {
                time: START_TIME_MS + STEP_MS,
                open: 1_000_500,
                high: 1_002_000,
                low: 1_000_100,
                close: 1_001_750,
                volume: 98_765,
            },
        ]
    }

    #[test]
    fn splitmix64_matches_reference_vectors() {
        let mut rng = SplitMix64::new(0);
        assert_eq!(rng.next_u64(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(rng.next_u64(), 0x6E78_9E6A_A1B9_65F4);
        assert_eq!(rng.next_u64(), 0x06C4_5D18_8009_454F);
        assert_eq!(rng.next_u64(), 0xF88B_B8A8_724C_81EC);
        let mut rng = SplitMix64::new(42);
        for _ in 0..100 {
            let value = rng.next_f64();
            assert!((0.0..1.0).contains(&value));
        }
    }

    #[test]
    fn fnv1a64_matches_reference_vectors() {
        assert_eq!(fnv1a64(b""), 0xCBF2_9CE4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xAF63_DC4C_8601_EC8C);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_F739_67E8);
    }

    #[test]
    fn generation_is_deterministic_per_seed() {
        let first = generate_bars(2_000, 7);
        let second = generate_bars(2_000, 7);
        assert_eq!(first, second);
        let other = generate_bars(2_000, 8);
        assert_ne!(first, other);
        assert_eq!(first.len(), 2_000);
        assert!(validate_bars(&first).is_ok());
        assert!(validate_bars(&other).is_ok());
    }

    #[test]
    fn generated_bars_satisfy_all_invariants() {
        let bars = generate_bars(5_000, 5_000);
        validate_bars(&bars).expect("generated bars are valid");
        assert_eq!(bars.len(), 5_000);
        assert_eq!(bars[0].time, START_TIME_MS);
        assert_eq!(bars[0].open, ANCHOR_TICKS);
        for pair in bars.windows(2) {
            assert_eq!(pair[1].time - pair[0].time, STEP_MS);
            assert_eq!(
                pair[1].open, pair[0].close,
                "bars open at the previous close"
            );
        }
        for bar in &bars {
            let upper = bar.open.max(bar.close);
            let lower = bar.open.min(bar.close);
            assert!(bar.high > upper, "generated bars always have an upper wick");
            assert!(bar.low < lower, "generated bars always have a lower wick");
            assert!(bar.low > 0);
            assert!(
                (500_000..=2_000_000).contains(&bar.close),
                "price stays plausible: {}",
                bar.close
            );
            assert!(bar.volume > 0);
        }
    }

    #[test]
    fn validate_rejects_each_violation() {
        let base = sample_bars()[0];
        validate_bars(&[base]).expect("base bar is valid");

        let mut non_increasing = sample_bars();
        non_increasing[1].time = non_increasing[0].time;
        assert_eq!(
            validate_bars(&non_increasing),
            Err(ValidationError {
                index: 1,
                reason: ValidationReason::NonIncreasingTime
            })
        );

        let mut out_of_order = sample_bars();
        out_of_order.swap(0, 1);
        assert_eq!(
            validate_bars(&out_of_order),
            Err(ValidationError {
                index: 1,
                reason: ValidationReason::NonIncreasingTime
            })
        );

        let mut unaligned = base;
        unaligned.time += 1;
        assert_eq!(
            validate_bars(&[unaligned]),
            Err(ValidationError {
                index: 0,
                reason: ValidationReason::TimeNotAlignedToMinute
            })
        );

        let mut zero_price = base;
        zero_price.low = 0;
        assert_eq!(
            validate_bars(&[zero_price]),
            Err(ValidationError {
                index: 0,
                reason: ValidationReason::NonPositivePrice
            })
        );

        let mut negative_volume = base;
        negative_volume.volume = -1;
        assert_eq!(
            validate_bars(&[negative_volume]),
            Err(ValidationError {
                index: 0,
                reason: ValidationReason::NegativeVolume
            })
        );

        let mut high_too_low = base;
        high_too_low.high = high_too_low.close - 1;
        assert_eq!(
            validate_bars(&[high_too_low]),
            Err(ValidationError {
                index: 0,
                reason: ValidationReason::InconsistentRange
            })
        );

        let mut low_too_high = base;
        low_too_high.low = low_too_high.open + 1;
        assert_eq!(
            validate_bars(&[low_too_high]),
            Err(ValidationError {
                index: 0,
                reason: ValidationReason::InconsistentRange
            })
        );

        let message = validate_bars(&[low_too_high])
            .expect_err("invalid")
            .to_string();
        assert!(message.contains("bar 0") && message.contains("high/low"));
    }

    #[test]
    fn csv_write_uses_fixed_decimal_format() {
        let bars = sample_bars();
        let mut output = Vec::new();
        write_csv(&bars, &mut output).expect("write to Vec");
        let text = String::from_utf8(output).expect("utf8");
        let lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(lines[0], CSV_HEADER);
        assert_eq!(
            lines[1],
            "1767225600000,100.0000,100.1200,99.9100,100.0500,1203.45"
        );
        assert_eq!(
            lines[2],
            "1767225660000,100.0500,100.2000,100.0100,100.1750,987.65"
        );
        assert_eq!(lines[3], "");
    }

    #[test]
    fn csv_round_trip_preserves_bars() {
        let bars = generate_bars(500, 500);
        let mut output = Vec::new();
        write_csv(&bars, &mut output).expect("write to Vec");
        let parsed = parse_csv(&output).expect("parse");
        assert_eq!(parsed, bars);
        validate_bars(&parsed).expect("parsed bars are valid");

        // CRLF line endings and a missing trailing newline are accepted.
        let crlf = String::from_utf8(output)
            .expect("utf8")
            .replace('\n', "\r\n");
        assert_eq!(
            parse_csv(crlf.trim_end().as_bytes()).expect("crlf parse"),
            bars
        );
    }

    #[test]
    fn csv_header_only_parses_to_empty_set() {
        assert_eq!(
            parse_csv(CSV_HEADER.as_bytes()).expect("header only"),
            Vec::new()
        );
        assert_eq!(
            parse_csv(format!("{CSV_HEADER}\n").as_bytes()).expect("header only"),
            Vec::new()
        );
        validate_bars(&[]).expect("empty set has no violations");
    }

    #[test]
    fn parse_csv_reports_structural_errors_with_line_numbers() {
        let error = parse_csv(b"time,open\n").expect_err("bad header");
        assert_eq!(error.line, 1);
        assert!(error.to_string().contains("expected header"));

        let error = parse_csv(b"").expect_err("empty input");
        assert_eq!(error.line, 1);

        let error = parse_csv(b"\xff\xfe").expect_err("bad utf8");
        assert_eq!(error.line, 1);

        let header = format!("{CSV_HEADER}\n");
        let short = format!("{header}1767225600000,100.0000,100.1200,99.9100,100.0500\n");
        let error = parse_csv(short.as_bytes()).expect_err("missing volume");
        assert_eq!(error.line, 2);
        assert!(error.to_string().contains("missing field 'volume'"));

        let extra =
            format!("{header}1767225600000,100.0000,100.1200,99.9100,100.0500,1203.45,closed\n");
        let error = parse_csv(extra.as_bytes()).expect_err("extra field");
        assert!(error.to_string().contains("found more"));

        let bad_decimals =
            format!("{header}1767225600000,100.0,100.1200,99.9100,100.0500,1203.45\n");
        let error = parse_csv(bad_decimals.as_bytes()).expect_err("bad price decimals");
        assert_eq!(error.line, 2);
        assert!(error.to_string().contains("field 'open'"));

        let bad_volume_decimals =
            format!("{header}1767225600000,100.0000,100.1200,99.9100,100.0500,1203.4\n");
        let error = parse_csv(bad_volume_decimals.as_bytes()).expect_err("bad volume decimals");
        assert!(error.to_string().contains("invalid volume"));

        let bad_time = format!("{header}not-a-time,100.0000,100.1200,99.9100,100.0500,1203.45\n");
        let error = parse_csv(bad_time.as_bytes()).expect_err("bad time");
        assert!(error.to_string().contains("field 'time'"));

        let blank_line =
            format!("{header}\n1767225600000,100.0000,100.1200,99.9100,100.0500,1203.45\n");
        let error = parse_csv(blank_line.as_bytes()).expect_err("blank line");
        assert_eq!(error.line, 2);
        assert!(error.to_string().contains("missing field 'open'"));
    }

    #[test]
    fn digest_writer_matches_slice_digest() {
        let mut writer = DigestWriter::new(Vec::new());
        writer.write_all(b"foo").expect("write foo");
        writer.write_all(b"bar").expect("write bar");
        writer.flush().expect("flush");
        assert_eq!(writer.bytes_written(), 6);
        assert_eq!(writer.digest(), fnv1a64(b"foobar"));
        assert_eq!(writer.digest(), 0x8594_4171_F739_67E8);
    }

    #[test]
    fn built_in_specs_are_consistent() {
        let mut names = std::collections::BTreeSet::new();
        for spec in ALL_FIXTURES {
            assert!(
                names.insert(spec.name),
                "duplicate fixture name {}",
                spec.name
            );
            assert_eq!(spec.seed, spec.bars as u64);
            assert!(spec.bars >= 1_000);
            assert!(spec.file_name.ends_with(".csv"));
        }
        assert_eq!(ALL_FIXTURES[0], COMMITTED_FIXTURE);
        assert_eq!(&ALL_FIXTURES[1..], &GENERATED_FIXTURES);
        assert_eq!(
            GENERATED_FIXTURES.map(|spec| spec.bars),
            [10_000, 100_000, 1_000_000]
        );
    }
}
