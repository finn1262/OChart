//! Deterministic benchmark workloads over the synthetic fixtures.

use std::fs::{self, File};
use std::hint::black_box;
use std::io::{BufWriter, Write};
use std::path::Path;

use crate::generator::{self, DigestWriter, FixtureSpec, SplitMix64, SyntheticBar};
use crate::stats::{IterationPlan, Summary, measure};

/// Width of the UTC bucket used by the `aggregate_5m` workload.
const AGGREGATE_BUCKET_MS: i64 = 5 * 60_000;
/// Number of binary-search lookups performed by the `lookup_100k` workload.
const LOOKUP_COUNT: usize = 100_000;
/// Salt mixed into fixture seeds for benchmark-only randomness (shuffle, lookup targets).
const WORKLOAD_SALT: u64 = 0x0C4A_27BE_4C00_0001;

#[derive(Debug, Clone, Copy)]
struct Workload {
    id: &'static str,
    description: &'static str,
    unit: &'static str,
}

const WORKLOADS: [Workload; 7] = [
    Workload {
        id: "generate",
        description: "generate synthetic 1m bars in memory (SplitMix64 fixed-point OHLCV)",
        unit: "ms/op",
    },
    Workload {
        id: "validate",
        description: "validate monotonic aligned timestamps, finite positive prices, OHLC range and volume",
        unit: "ms/op",
    },
    Workload {
        id: "normalize",
        description: "deterministic shuffle, stable sort by time, dedupe by time and re-validate",
        unit: "ms/op",
    },
    Workload {
        id: "aggregate_5m",
        description: "roll 1m bars into epoch-aligned UTC 5m buckets (OHLCV rollup, then validate)",
        unit: "ms/op",
    },
    Workload {
        id: "lookup_100k",
        description: "100,000 binary searches by timestamp over the fixture",
        unit: "ms/100k lookups",
    },
    Workload {
        id: "csv_write",
        description: "serialize the fixture to CSV on disk (64 KiB chunks, 1 MiB BufWriter, FNV-1a digest)",
        unit: "ms/file",
    },
    Workload {
        id: "csv_read_validate",
        description: "read the CSV file from disk, parse and validate every bar",
        unit: "ms/file",
    },
];

/// Result of one workload on one fixture, ready for report rendering.
#[derive(Debug, Clone)]
pub struct Measurement {
    /// Workload identifier (for example `csv_read_validate`).
    pub workload: &'static str,
    /// One-line description of the measured operation.
    pub description: &'static str,
    /// Fixture name (for example `synthetic-1m-100k`).
    pub fixture: &'static str,
    /// Number of bars in the fixture.
    pub bars: usize,
    /// Fixture PRNG seed.
    pub seed: u64,
    /// Unit of the timing numbers.
    pub unit: &'static str,
    /// Warmup and measured iteration counts.
    pub plan: IterationPlan,
    /// Timing summary in milliseconds.
    pub summary: Summary,
    /// Deterministic checksum of the last measured run (digest for CSV workloads).
    pub checksum: u64,
    /// File size in bytes for CSV workloads.
    pub bytes: Option<u64>,
}

/// Iteration counts per fixture size; `--quick` and `--iterations` shrink them for fast runs.
pub fn plan_for(
    spec: FixtureSpec,
    quick: bool,
    iterations_override: Option<usize>,
) -> IterationPlan {
    let (warmup, measured) = match spec.bars {
        0..=10_000 => (2, if quick { 5 } else { 15 }),
        10_001..=100_000 => (2, if quick { 3 } else { 10 }),
        _ => (1, if quick { 1 } else { 7 }),
    };
    match iterations_override {
        Some(count) => IterationPlan {
            warmup: warmup.min(1),
            measured: count,
        },
        None => IterationPlan { warmup, measured },
    }
}

/// Runs every workload on every selected fixture and self-checks deterministic checksums.
///
/// `out_dir` receives the CSV files written and read by the CSV workloads.
pub fn run_all(
    quick: bool,
    iterations_override: Option<usize>,
    out_dir: &Path,
) -> Result<Vec<Measurement>, String> {
    let specs: &[FixtureSpec] = if quick {
        &generator::GENERATED_FIXTURES[..2]
    } else {
        &generator::GENERATED_FIXTURES
    };
    let mut all = Vec::new();
    for &spec in specs {
        let plan = plan_for(spec, quick, iterations_override);
        let bars = generator::generate_bars(spec.bars, spec.seed);
        generator::validate_bars(&bars)
            .map_err(|error| format!("{}: generated bars are invalid: {error}", spec.name))?;
        let csv_path = out_dir.join(spec.file_name);
        let (prepared_digest, prepared_bytes) = write_csv_file(&bars, &csv_path)?;
        let expected_generate = generate_checksum_of(&bars);
        let expected_buckets = aggregate_5m(&bars).len() as u64;

        let mut measurements = Vec::with_capacity(WORKLOADS.len());
        for workload in WORKLOADS {
            measurements.push(run_workload(workload, spec, &bars, &csv_path, plan)?);
        }

        let checksum = |id: &str| -> Result<u64, String> {
            measurements
                .iter()
                .find(|measurement| measurement.workload == id)
                .map(|measurement| measurement.checksum)
                .ok_or_else(|| format!("{}: missing workload '{id}'", spec.name))
        };
        if checksum("generate")? != expected_generate {
            return Err(format!("{}: generate checksum mismatch", spec.name));
        }
        if checksum("validate")? != 1 {
            return Err(format!("{}: generated fixture failed validate", spec.name));
        }
        if checksum("normalize")? != bars.len() as u64 {
            return Err(format!("{}: normalize checksum mismatch", spec.name));
        }
        if checksum("aggregate_5m")? != expected_buckets
            || expected_buckets != bars.len().div_ceil(5) as u64
        {
            return Err(format!("{}: aggregate_5m checksum mismatch", spec.name));
        }
        let write_digest = checksum("csv_write")?;
        let read_digest = checksum("csv_read_validate")?;
        if write_digest != read_digest || write_digest != prepared_digest {
            return Err(format!(
                "{}: CSV digest mismatch (write {write_digest:#018x}, read {read_digest:#018x}, prepared {prepared_digest:#018x})",
                spec.name
            ));
        }
        for measurement in &measurements {
            if let Some(bytes) = measurement.bytes
                && bytes != prepared_bytes
            {
                return Err(format!(
                    "{}: {} reported {bytes} bytes, expected {prepared_bytes}",
                    spec.name, measurement.workload
                ));
            }
        }
        all.extend(measurements);
    }
    Ok(all)
}

fn run_workload(
    workload: Workload,
    spec: FixtureSpec,
    bars: &[SyntheticBar],
    csv_path: &Path,
    plan: IterationPlan,
) -> Result<Measurement, String> {
    // Pure read-only workloads receive their input through `black_box` inside the timed closure
    // so the optimizer cannot hoist the loop-invariant work out of the measurement loop.
    let (summary, checksum) = match workload.id {
        "generate" => measure(plan, || Ok(generate_checksum(spec.bars, spec.seed)))?,
        "validate" => measure(plan, || Ok(validate_checksum(black_box(bars))))?,
        "normalize" => measure(plan, || Ok(normalize_checksum(black_box(bars), spec.seed)))?,
        "aggregate_5m" => measure(plan, || Ok(aggregate_5m_checksum(black_box(bars))))?,
        "lookup_100k" => measure(plan, || Ok(lookup_checksum(black_box(bars), spec.seed)))?,
        "csv_write" => measure(plan, || {
            write_csv_file(bars, csv_path).map(|(digest, _)| digest)
        })?,
        "csv_read_validate" => measure(plan, || read_and_validate_csv(csv_path, spec.bars))?,
        other => return Err(format!("unknown workload '{other}'")),
    };
    let bytes = if workload.id.starts_with("csv_") {
        Some(
            fs::metadata(csv_path)
                .map(|meta| meta.len())
                .map_err(|error| format!("cannot stat {}: {error}", csv_path.display()))?,
        )
    } else {
        None
    };
    Ok(Measurement {
        workload: workload.id,
        description: workload.description,
        fixture: spec.name,
        bars: spec.bars,
        seed: spec.seed,
        unit: workload.unit,
        plan,
        summary,
        checksum,
        bytes,
    })
}

fn write_csv_file(bars: &[SyntheticBar], csv_path: &Path) -> Result<(u64, u64), String> {
    let file = File::create(csv_path)
        .map_err(|error| format!("cannot create {}: {error}", csv_path.display()))?;
    let buffered = BufWriter::with_capacity(1024 * 1024, file);
    let mut writer = DigestWriter::new(buffered);
    generator::write_csv(bars, &mut writer)
        .map_err(|error| format!("cannot write {}: {error}", csv_path.display()))?;
    writer
        .flush()
        .map_err(|error| format!("cannot flush {}: {error}", csv_path.display()))?;
    let digest = writer.digest();
    let bytes = writer.bytes_written();
    drop(writer);
    Ok((digest, bytes))
}

fn read_and_validate_csv(csv_path: &Path, expected_bars: usize) -> Result<u64, String> {
    let bytes = fs::read(csv_path)
        .map_err(|error| format!("cannot read {}: {error}", csv_path.display()))?;
    let bars =
        generator::parse_csv(&bytes).map_err(|error| format!("{}: {error}", csv_path.display()))?;
    if bars.len() != expected_bars {
        return Err(format!(
            "{}: expected {expected_bars} bars, parsed {}",
            csv_path.display(),
            bars.len()
        ));
    }
    generator::validate_bars(&bars).map_err(|error| format!("{}: {error}", csv_path.display()))?;
    Ok(generator::fnv1a64(&bytes))
}

fn generate_checksum_of(bars: &[SyntheticBar]) -> u64 {
    let tail = bars.last().map_or(0, |bar| bar.close as u64);
    (bars.len() as u64) ^ (tail << 1)
}

fn generate_checksum(bars: usize, seed: u64) -> u64 {
    let generated = generator::generate_bars(bars, seed);
    let checksum = generate_checksum_of(&generated);
    black_box(generated);
    checksum
}

fn validate_checksum(bars: &[SyntheticBar]) -> u64 {
    u64::from(generator::validate_bars(bars).is_ok())
}

fn normalize_checksum(bars: &[SyntheticBar], seed: u64) -> u64 {
    let mut working = bars.to_vec();
    // Deterministic Fisher-Yates shuffle so the sort sees an unsorted permutation.
    let mut rng = SplitMix64::new(seed ^ WORKLOAD_SALT);
    for index in (1..working.len()).rev() {
        let bound = (index + 1) as u64;
        let pick = ((u128::from(rng.next_u64()) * u128::from(bound)) >> 64) as usize;
        working.swap(index, pick);
    }
    working.sort_by_key(|bar| bar.time);
    working.dedup_by_key(|bar| bar.time);
    if generator::validate_bars(&working).is_err() {
        return 0;
    }
    working.len() as u64
}

/// Simplified 5-minute OHLCV rollup over sorted 1m bars (benchmark workload only; the production
/// aggregator with complete-bucket semantics arrives with `ochart-data` in M4).
fn aggregate_5m(bars: &[SyntheticBar]) -> Vec<SyntheticBar> {
    let mut rolled: Vec<SyntheticBar> = Vec::with_capacity(bars.len() / 5 + 1);
    for bar in bars {
        let bucket = bar.time - bar.time.rem_euclid(AGGREGATE_BUCKET_MS);
        if let Some(last) = rolled.last_mut()
            && last.time == bucket
        {
            last.high = last.high.max(bar.high);
            last.low = last.low.min(bar.low);
            last.close = bar.close;
            last.volume += bar.volume;
            continue;
        }
        rolled.push(SyntheticBar {
            time: bucket,
            open: bar.open,
            high: bar.high,
            low: bar.low,
            close: bar.close,
            volume: bar.volume,
        });
    }
    rolled
}

fn aggregate_5m_checksum(bars: &[SyntheticBar]) -> u64 {
    let rolled = aggregate_5m(bars);
    if generator::validate_bars(&rolled).is_err() {
        return 0;
    }
    rolled.len() as u64
}

fn lookup_checksum(bars: &[SyntheticBar], seed: u64) -> u64 {
    if bars.is_empty() {
        return 0;
    }
    let mut rng = SplitMix64::new(seed ^ WORKLOAD_SALT.rotate_left(17));
    let mut accumulator = 0u64;
    let bound = bars.len() as u64;
    for _ in 0..LOOKUP_COUNT {
        let pick = ((u128::from(rng.next_u64()) * u128::from(bound)) >> 64) as usize;
        let target = bars[pick.min(bars.len() - 1)].time;
        if let Ok(found) = bars.binary_search_by_key(&target, |bar| bar.time) {
            accumulator = accumulator.rotate_left(1) ^ (found as u64);
        }
    }
    accumulator
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generator::{COMMITTED_FIXTURE, GENERATED_FIXTURES};

    #[test]
    fn iteration_plans_shrink_in_quick_mode_and_honor_override() {
        let full = plan_for(GENERATED_FIXTURES[2], false, None);
        assert_eq!((full.warmup, full.measured), (1, 7));
        let quick = plan_for(GENERATED_FIXTURES[0], true, None);
        assert_eq!((quick.warmup, quick.measured), (2, 5));
        let overridden = plan_for(GENERATED_FIXTURES[1], false, Some(3));
        assert_eq!((overridden.warmup, overridden.measured), (1, 3));
    }

    #[test]
    fn aggregate_rolls_one_minute_bars_into_five_minute_buckets() {
        let bars = generator::generate_bars(COMMITTED_FIXTURE.bars, COMMITTED_FIXTURE.seed);
        let rolled = aggregate_5m(&bars);
        assert_eq!(rolled.len(), bars.len() / 5);
        generator::validate_bars(&rolled).expect("aggregated bars are valid");
        for (index, bucket) in rolled.iter().enumerate() {
            let chunk = &bars[index * 5..(index + 1) * 5];
            assert_eq!(bucket.time, chunk[0].time);
            assert_eq!(bucket.open, chunk[0].open);
            assert_eq!(bucket.close, chunk[4].close);
            assert_eq!(
                bucket.high,
                chunk.iter().map(|bar| bar.high).max().expect("non-empty")
            );
            assert_eq!(
                bucket.low,
                chunk.iter().map(|bar| bar.low).min().expect("non-empty")
            );
            assert_eq!(
                bucket.volume,
                chunk.iter().map(|bar| bar.volume).sum::<i64>()
            );
        }
    }

    #[test]
    fn normalize_and_lookup_are_deterministic_and_valid() {
        let bars = generator::generate_bars(1_000, 1_000);
        assert_eq!(normalize_checksum(&bars, 1_000), 1_000);
        assert_eq!(validate_checksum(&bars), 1);
        let first = lookup_checksum(&bars, 1_000);
        let second = lookup_checksum(&bars, 1_000);
        assert_eq!(first, second);
        let other = lookup_checksum(&bars, 1_001);
        assert_ne!(first, other);
        assert_eq!(generate_checksum(1_000, 1_000), generate_checksum_of(&bars));
    }

    #[test]
    fn quick_plan_skips_the_million_bar_fixture() {
        assert_eq!(GENERATED_FIXTURES.len(), 3);
        assert_eq!(GENERATED_FIXTURES[2].bars, 1_000_000);
    }
}
