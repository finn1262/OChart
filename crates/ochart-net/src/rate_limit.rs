//! Token-bucket rate limiter with injectable clock and waiter.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::cancel::CancelToken;
use crate::error::{NetError, NetErrorKind};

/// Maximum time a single blocking wait sleeps before re-checking cancellation.
const WAIT_SLICE_MS: u64 = 25;

/// Monotonic millisecond clock abstraction.
pub trait Clock {
    /// Returns a monotonic timestamp in milliseconds.
    fn now_ms(&self) -> u64;
}

/// Blocking wait abstraction so rate limiter tests stay instant and deterministic.
pub trait Waiter {
    /// Sleeps for approximately `milliseconds`.
    fn wait_ms(&mut self, milliseconds: u64);
}

/// Process-wide monotonic clock backed by [`Instant`].
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

static PROCESS_START: OnceLock<Instant> = OnceLock::new();

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        let start = PROCESS_START.get_or_init(Instant::now);
        u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// Real waiter that sleeps the calling thread.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemWaiter;

impl Waiter for SystemWaiter {
    fn wait_ms(&mut self, milliseconds: u64) {
        if milliseconds > 0 {
            std::thread::sleep(Duration::from_millis(milliseconds));
        }
    }
}

/// Token-bucket rate limiter.
///
/// The bucket starts full with `burst` tokens and refills at
/// `rate_per_second` tokens per second up to `burst`. Every accepted
/// acquisition consumes one token. The bucket is not internally synchronized;
/// wrap it in a mutex when sharing it between threads.
#[derive(Debug, Clone)]
pub struct RateLimiter {
    rate_per_second: f64,
    burst: f64,
    tokens: f64,
    last_refill_ms: u64,
    initialized: bool,
}

impl RateLimiter {
    /// Creates a limiter with the given sustained rate and burst capacity.
    ///
    /// # Errors
    ///
    /// Returns [`NetErrorKind::InvalidRequest`] unless `rate_per_second` is
    /// finite and positive and `burst` is finite and at least `1.0`.
    pub fn new(rate_per_second: f64, burst: f64) -> Result<Self, NetError> {
        if !rate_per_second.is_finite() || rate_per_second <= 0.0 {
            return Err(invalid(
                "rate_per_second must be finite and greater than zero",
            ));
        }
        if !burst.is_finite() || burst < 1.0 {
            return Err(invalid("burst must be finite and at least 1.0"));
        }
        Ok(Self {
            rate_per_second,
            burst,
            tokens: burst,
            last_refill_ms: 0,
            initialized: false,
        })
    }

    /// Returns the configured sustained rate in tokens per second.
    pub fn rate_per_second(&self) -> f64 {
        self.rate_per_second
    }

    /// Returns the configured burst capacity in tokens.
    pub fn burst(&self) -> f64 {
        self.burst
    }

    /// Consumes one token if available without waiting.
    pub fn try_acquire(&mut self, clock: &dyn Clock) -> bool {
        self.refill(clock.now_ms());
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }

    /// Returns the number of tokens currently available.
    pub fn available_tokens(&mut self, clock: &dyn Clock) -> f64 {
        self.refill(clock.now_ms());
        self.tokens
    }

    /// Returns how many milliseconds until one token is available (`0` if ready now).
    pub fn wait_ms_for_token(&mut self, clock: &dyn Clock) -> u64 {
        self.refill(clock.now_ms());
        if self.tokens >= 1.0 {
            return 0;
        }
        let missing = 1.0 - self.tokens;
        let millis = (missing / self.rate_per_second * 1000.0).ceil();
        if !millis.is_finite() || millis <= 0.0 {
            0
        } else if millis >= u64::MAX as f64 {
            u64::MAX
        } else {
            millis as u64
        }
    }

    /// Waits until a token is available and consumes it.
    ///
    /// The wait is sliced into short sleeps so cancellation is observed within
    /// roughly [`WAIT_SLICE_MS`] milliseconds.
    ///
    /// # Errors
    ///
    /// Returns [`NetErrorKind::Cancelled`] if `cancel` is or becomes cancelled.
    pub fn acquire(
        &mut self,
        clock: &dyn Clock,
        waiter: &mut dyn Waiter,
        cancel: &CancelToken,
    ) -> Result<(), NetError> {
        loop {
            if cancel.is_cancelled() {
                return Err(NetError::new(
                    NetErrorKind::Cancelled,
                    "rate limiter wait was cancelled",
                ));
            }
            if self.try_acquire(clock) {
                return Ok(());
            }
            let wait = self.wait_ms_for_token(clock).clamp(1, WAIT_SLICE_MS);
            waiter.wait_ms(wait);
        }
    }

    fn refill(&mut self, now_ms: u64) {
        if !self.initialized {
            self.initialized = true;
            self.last_refill_ms = now_ms;
            self.tokens = self.burst;
            return;
        }
        let elapsed = now_ms.saturating_sub(self.last_refill_ms);
        if elapsed == 0 {
            return;
        }
        self.last_refill_ms = now_ms;
        let added = elapsed as f64 * self.rate_per_second / 1000.0;
        self.tokens = (self.tokens + added).min(self.burst);
    }
}

fn invalid(message: &str) -> NetError {
    NetError::new(NetErrorKind::InvalidRequest, message)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::{Clock, RateLimiter, Waiter};
    use crate::cancel::CancelToken;

    #[derive(Default)]
    struct MockClock {
        now_ms: Mutex<u64>,
    }

    impl MockClock {
        fn advance(&self, millis: u64) {
            let mut now = self.now_ms.lock().expect("lock");
            *now += millis;
        }
    }

    impl Clock for MockClock {
        fn now_ms(&self) -> u64 {
            *self.now_ms.lock().expect("lock")
        }
    }

    struct MockWaiter {
        clock: Arc<MockClock>,
        waited_ms: u64,
        sleeps: u32,
    }

    impl Waiter for MockWaiter {
        fn wait_ms(&mut self, milliseconds: u64) {
            self.waited_ms += milliseconds;
            self.sleeps += 1;
            self.clock.advance(milliseconds);
        }
    }

    #[test]
    fn validates_configuration() {
        assert!(RateLimiter::new(5.0, 5.0).is_ok());
        assert!(RateLimiter::new(0.0, 1.0).is_err());
        assert!(RateLimiter::new(-1.0, 1.0).is_err());
        assert!(RateLimiter::new(f64::NAN, 1.0).is_err());
        assert!(RateLimiter::new(1.0, 0.5).is_err());
        assert!(RateLimiter::new(1.0, f64::INFINITY).is_err());
    }

    #[test]
    fn burst_then_sustained_rate() {
        let clock = MockClock::default();
        let mut limiter = RateLimiter::new(2.0, 3.0).expect("valid");
        assert!(limiter.try_acquire(&clock));
        assert!(limiter.try_acquire(&clock));
        assert!(limiter.try_acquire(&clock));
        assert!(!limiter.try_acquire(&clock));
        clock.advance(499);
        assert!(!limiter.try_acquire(&clock));
        clock.advance(1);
        assert!(limiter.try_acquire(&clock));
        clock.advance(5_000);
        assert_eq!(limiter.available_tokens(&clock), 3.0);
        clock.advance(500);
        assert!((limiter.available_tokens(&clock) - 3.0).abs() < 1e-9);
    }

    #[test]
    fn acquire_waits_in_slices_and_respects_cancel() {
        let clock = Arc::new(MockClock::default());
        let mut limiter = RateLimiter::new(10.0, 1.0).expect("valid");
        let cancel = CancelToken::new();
        let mut waiter = MockWaiter {
            clock: Arc::clone(&clock),
            waited_ms: 0,
            sleeps: 0,
        };
        limiter
            .acquire(&*clock, &mut waiter, &cancel)
            .expect("first token");
        assert_eq!(waiter.waited_ms, 0);
        limiter
            .acquire(&*clock, &mut waiter, &cancel)
            .expect("second token");
        assert_eq!(waiter.waited_ms, 100);
        assert!(
            waiter.sleeps >= 4,
            "wait must be sliced, got {} sleeps",
            waiter.sleeps
        );

        let cancelled = CancelToken::new();
        cancelled.cancel();
        let error = limiter
            .acquire(&*clock, &mut waiter, &cancelled)
            .expect_err("cancelled");
        assert_eq!(error.kind(), crate::NetErrorKind::Cancelled);

        let mut slow = RateLimiter::new(0.001, 1.0).expect("valid");
        assert!(slow.try_acquire(&*clock));
        assert!(slow.wait_ms_for_token(&*clock) > 0);
    }
}
