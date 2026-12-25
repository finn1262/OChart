//! Timing sample collection and percentile summary statistics.

use std::hint::black_box;
use std::time::Instant;

/// Warmup and measured iteration counts for one workload on one fixture size.
#[derive(Debug, Clone, Copy)]
pub struct IterationPlan {
    /// Unmeasured warmup iterations executed before sampling.
    pub warmup: usize,
    /// Measured iterations included in the summary.
    pub measured: usize,
}

/// Summary statistics of one workload's samples, in milliseconds.
#[derive(Debug, Clone, Copy)]
pub struct Summary {
    /// Number of measured samples.
    pub count: usize,
    /// Fastest sample.
    pub min: f64,
    /// Median (50th percentile).
    pub p50: f64,
    /// 95th percentile.
    pub p95: f64,
    /// 99th percentile.
    pub p99: f64,
    /// Slowest sample.
    pub max: f64,
    /// Arithmetic mean.
    pub mean: f64,
}

/// Collects `plan.warmup` warmup runs and `plan.measured` timed runs of `operation`.
///
/// Returns the summary and the checksum produced by the last measured run. Errors abort the
/// benchmark instead of being recorded as zero-time samples.
pub fn measure(
    plan: IterationPlan,
    mut operation: impl FnMut() -> Result<u64, String>,
) -> Result<(Summary, u64), String> {
    if plan.measured == 0 {
        return Err("iteration plan has zero measured iterations".to_owned());
    }
    let mut checksum = 0u64;
    for _ in 0..plan.warmup {
        checksum = black_box(operation()?);
    }
    let mut samples = Vec::with_capacity(plan.measured);
    for _ in 0..plan.measured {
        let started = Instant::now();
        let value = operation()?;
        let elapsed = started.elapsed();
        checksum = black_box(value);
        samples.push(elapsed.as_secs_f64() * 1000.0);
    }
    Ok((summarize(&samples)?, checksum))
}

/// Computes min, p50, p95, p99, max and mean from `samples_ms`.
///
/// Percentiles use linear interpolation between closest ranks (the R-7 / NumPy default):
/// `h = (n - 1) * q` and the value at `h` is interpolated between `floor(h)` and `ceil(h)`.
pub fn summarize(samples_ms: &[f64]) -> Result<Summary, String> {
    if samples_ms.is_empty() {
        return Err("cannot summarize zero samples".to_owned());
    }
    let mut sorted = samples_ms.to_vec();
    for sample in &sorted {
        if !sample.is_finite() || *sample < 0.0 {
            return Err(format!("invalid timing sample: {sample}"));
        }
    }
    sorted.sort_by(f64::total_cmp);
    let count = sorted.len();
    let mean = sorted.iter().sum::<f64>() / count as f64;
    Ok(Summary {
        count,
        min: sorted[0],
        p50: percentile(&sorted, 0.50),
        p95: percentile(&sorted, 0.95),
        p99: percentile(&sorted, 0.99),
        max: sorted[count - 1],
        mean,
    })
}

fn percentile(sorted: &[f64], quantile: f64) -> f64 {
    if sorted.len() == 1 {
        return sorted[0];
    }
    let position = (sorted.len() - 1) as f64 * quantile;
    let lower = position.floor() as usize;
    let upper = position.ceil() as usize;
    let fraction = position - lower as f64;
    sorted[lower] + (sorted[upper] - sorted[lower]) * fraction
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_interpolate_between_closest_ranks() {
        let samples = [5.0, 1.0, 4.0, 2.0, 3.0];
        let summary = summarize(&samples).expect("valid samples");
        assert_eq!(summary.count, 5);
        assert_eq!(summary.min, 1.0);
        assert_eq!(summary.max, 5.0);
        assert_eq!(summary.p50, 3.0);
        assert!((summary.p95 - 4.8).abs() < 1e-12, "p95 = {}", summary.p95);
        assert!((summary.p99 - 4.96).abs() < 1e-12, "p99 = {}", summary.p99);
        assert!((summary.mean - 3.0).abs() < 1e-12);
    }

    #[test]
    fn single_sample_and_invalid_samples_are_handled() {
        let single = summarize(&[2.5]).expect("single sample");
        assert_eq!(single.p50, 2.5);
        assert_eq!(single.p99, 2.5);
        assert!(summarize(&[]).is_err());
        assert!(summarize(&[1.0, f64::NAN]).is_err());
        assert!(summarize(&[-1.0]).is_err());
    }

    #[test]
    fn measure_runs_warmup_and_measured_iterations() {
        let mut calls = 0u64;
        let plan = IterationPlan {
            warmup: 2,
            measured: 4,
        };
        let (summary, checksum) = measure(plan, || {
            calls += 1;
            Ok(calls)
        })
        .expect("measure succeeds");
        assert_eq!(calls, 6);
        assert_eq!(checksum, 6);
        assert_eq!(summary.count, 4);
        assert!(summary.min >= 0.0 && summary.min <= summary.p50 && summary.p50 <= summary.max);
        let zero = IterationPlan {
            warmup: 2,
            measured: 0,
        };
        assert!(measure(zero, || Ok(1)).is_err());
    }
}
