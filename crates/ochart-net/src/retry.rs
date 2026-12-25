//! Retry policy with capped exponential backoff and injectable jitter.

use crate::error::{NetError, NetErrorKind};

/// Source of uniform random values in `[0.0, 1.0)` used to jitter backoff delays.
pub trait JitterSource {
    /// Returns the next uniform value in `[0.0, 1.0)`.
    fn next_unit(&mut self) -> f64;
}

/// Small deterministic xorshift64* generator for tests and non-security jitter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XorShift64 {
    state: u64,
}

impl XorShift64 {
    /// Creates a generator from `seed` (zero is replaced with a fixed non-zero constant).
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    /// Returns the next pseudo-random 64-bit value.
    pub fn next_u64(&mut self) -> u64 {
        let mut value = self.state;
        value ^= value >> 12;
        value ^= value << 25;
        value ^= value >> 27;
        self.state = value;
        value.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

impl JitterSource for XorShift64 {
    fn next_unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Retry policy for connection and request failures.
///
/// `max_attempts` counts the initial attempt, so `max_attempts == 1` disables
/// retries. `compute_delay` takes a zero-based retry index (0 is the delay
/// before the second attempt) and returns milliseconds: capped exponential
/// `base_ms * 2^attempt` (at most `max_ms`), then scaled by a uniform factor in
/// `[1 - jitter, 1 + jitter]` (clamped to `[0, max_ms]`). `jitter == 0.0`
/// disables jitter. There is no I/O here; callers sleep and re-issue requests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetryPolicy {
    /// Delay before the first retry, in milliseconds.
    pub base_ms: u64,
    /// Upper bound on any single delay, in milliseconds.
    pub max_ms: u64,
    /// Total attempts allowed including the initial one (at least 1).
    pub max_attempts: u32,
    /// Jitter fraction in `[0.0, 1.0]`; `0.0` means deterministic delays.
    pub jitter: f64,
}

impl RetryPolicy {
    /// Validates and creates a retry policy.
    ///
    /// # Errors
    ///
    /// Returns [`NetErrorKind::InvalidRequest`] unless `max_attempts >= 1`,
    /// `base_ms >= 1`, `base_ms <= max_ms` and `jitter` is finite in `[0.0, 1.0]`.
    pub fn new(
        base_ms: u64,
        max_ms: u64,
        max_attempts: u32,
        jitter: f64,
    ) -> Result<Self, NetError> {
        if max_attempts == 0 {
            return Err(invalid("max_attempts must be at least 1"));
        }
        if base_ms == 0 || base_ms > max_ms {
            return Err(invalid("require 1 <= base_ms <= max_ms"));
        }
        if !jitter.is_finite() || !(0.0..=1.0).contains(&jitter) {
            return Err(invalid("jitter must be a finite value in [0.0, 1.0]"));
        }
        Ok(Self {
            base_ms,
            max_ms,
            max_attempts,
            jitter,
        })
    }

    /// Returns `true` while another attempt is allowed after `attempts_made` attempts.
    pub fn should_retry(&self, attempts_made: u32) -> bool {
        attempts_made < self.max_attempts
    }

    /// Computes the delay in milliseconds before retry number `attempt` (zero-based).
    ///
    /// Pass `jitter == 0.0` policies a cheap [`XorShift64`] anyway, or call this
    /// with any [`JitterSource`] implementation. The random source is not
    /// consulted when `jitter == 0.0`, so delays stay deterministic.
    pub fn compute_delay<R: JitterSource + ?Sized>(&self, attempt: u32, rng: &mut R) -> u64 {
        let factor = 1u64.checked_shl(attempt.min(62)).unwrap_or(u64::MAX);
        let capped = self.base_ms.saturating_mul(factor).min(self.max_ms);
        if self.jitter == 0.0 {
            return capped;
        }
        let unit = rng.next_unit().clamp(0.0, 1.0);
        let scale = 1.0 + (unit * 2.0 - 1.0) * self.jitter;
        let jittered = (capped as f64 * scale).round();
        if jittered <= 0.0 {
            0
        } else if jittered >= self.max_ms as f64 {
            self.max_ms
        } else {
            jittered as u64
        }
    }
}

fn invalid(message: &str) -> NetError {
    NetError::new(NetErrorKind::InvalidRequest, message)
}

#[cfg(test)]
mod tests {
    use super::{JitterSource, RetryPolicy, XorShift64};

    struct FixedJitter(f64);

    impl JitterSource for FixedJitter {
        fn next_unit(&mut self) -> f64 {
            self.0
        }
    }

    #[test]
    fn validates_constructor() {
        assert!(RetryPolicy::new(100, 1_000, 3, 0.2).is_ok());
        assert!(RetryPolicy::new(100, 1_000, 0, 0.2).is_err());
        assert!(RetryPolicy::new(0, 1_000, 3, 0.2).is_err());
        assert!(RetryPolicy::new(2_000, 1_000, 3, 0.2).is_err());
        assert!(RetryPolicy::new(100, 1_000, 3, -0.1).is_err());
        assert!(RetryPolicy::new(100, 1_000, 3, 1.1).is_err());
        assert!(RetryPolicy::new(100, 1_000, 3, f64::NAN).is_err());
    }

    #[test]
    fn capped_exponential_without_jitter() {
        let policy = RetryPolicy::new(100, 1_000, 5, 0.0).expect("valid");
        let mut rng = XorShift64::new(1);
        let delays: Vec<u64> = (0..7)
            .map(|attempt| policy.compute_delay(attempt, &mut rng))
            .collect();
        assert_eq!(delays, vec![100, 200, 400, 800, 1_000, 1_000, 1_000]);
    }

    #[test]
    fn jitter_stays_within_bounds_and_is_deterministic() {
        let policy = RetryPolicy::new(100, 1_000, 4, 0.25).expect("valid");
        let mut first = XorShift64::new(42);
        let mut second = XorShift64::new(42);
        for attempt in 0..6 {
            let a = policy.compute_delay(attempt, &mut first);
            let b = policy.compute_delay(attempt, &mut second);
            assert_eq!(a, b);
            let capped = (100u64.saturating_mul(1u64 << attempt)).min(1_000);
            assert!(a >= (capped as f64 * 0.75).floor() as u64);
            assert!(a <= capped + capped / 4);
        }
        let low = RetryPolicy::new(100, 1_000, 3, 1.0).expect("valid");
        assert_eq!(low.compute_delay(0, &mut FixedJitter(0.0)), 0);
        assert_eq!(low.compute_delay(0, &mut FixedJitter(0.5)), 100);
        assert_eq!(low.compute_delay(0, &mut FixedJitter(1.0)), 200);
        assert_eq!(low.compute_delay(5, &mut FixedJitter(1.0)), 1_000);
        assert!(policy.should_retry(3));
        assert!(!policy.should_retry(4));
    }
}
