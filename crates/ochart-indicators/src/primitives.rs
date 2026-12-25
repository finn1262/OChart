//! Pure rolling-window primitives shared by the built-in incremental states.
//!
//! Every window is deterministic, allocation-free after construction and snapshot-able by
//! cloning. Warmup positions return `f64::NAN` until the window holds enough values.

use std::collections::VecDeque;

/// Simple moving average over the last `period` pushed values.
#[derive(Debug, Clone)]
pub(crate) struct SmaCore {
    period: usize,
    window: VecDeque<f64>,
    sum: f64,
    current: f64,
}

impl SmaCore {
    pub(crate) fn new(period: usize) -> Self {
        Self {
            period,
            window: VecDeque::with_capacity(period),
            sum: 0.0,
            current: f64::NAN,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.window.clear();
        self.sum = 0.0;
        self.current = f64::NAN;
    }

    pub(crate) fn push(&mut self, value: f64) {
        self.window.push_back(value);
        self.sum += value;
        if self.window.len() > self.period
            && let Some(oldest) = self.window.pop_front()
        {
            self.sum -= oldest;
        }
        self.current = if self.window.len() == self.period {
            self.sum / self.period as f64
        } else {
            f64::NAN
        };
    }

    pub(crate) fn value(&self) -> f64 {
        self.current
    }
}

/// Exponential moving average seeded with the simple mean of the first `period` values.
#[derive(Debug, Clone)]
pub(crate) struct EmaCore {
    period: usize,
    alpha: f64,
    seed_sum: f64,
    seed_count: usize,
    current: f64,
    ready: bool,
}

impl EmaCore {
    pub(crate) fn new(period: usize) -> Self {
        let period_f = period as f64;
        Self {
            period,
            alpha: 2.0 / (period_f + 1.0),
            seed_sum: 0.0,
            seed_count: 0,
            current: f64::NAN,
            ready: false,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.seed_sum = 0.0;
        self.seed_count = 0;
        self.current = f64::NAN;
        self.ready = false;
    }

    pub(crate) fn push(&mut self, value: f64) {
        if self.ready {
            self.current = self.alpha * value + (1.0 - self.alpha) * self.current;
            return;
        }
        self.seed_sum += value;
        self.seed_count += 1;
        if self.seed_count == self.period {
            self.current = self.seed_sum / self.period as f64;
            self.ready = true;
        }
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.ready
    }

    pub(crate) fn value(&self) -> f64 {
        self.current
    }
}

/// Wilder smoothing (used by RSI and ATR): simple mean seed over the first `period` values,
/// then `(previous * (period - 1) + value) / period`.
#[derive(Debug, Clone)]
pub(crate) struct WilderCore {
    period: usize,
    seed_sum: f64,
    seed_count: usize,
    current: f64,
    ready: bool,
}

impl WilderCore {
    pub(crate) fn new(period: usize) -> Self {
        Self {
            period,
            seed_sum: 0.0,
            seed_count: 0,
            current: f64::NAN,
            ready: false,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.seed_sum = 0.0;
        self.seed_count = 0;
        self.current = f64::NAN;
        self.ready = false;
    }

    pub(crate) fn push(&mut self, value: f64) {
        if self.ready {
            let period_f = self.period as f64;
            self.current = (self.current * (period_f - 1.0) + value) / period_f;
            return;
        }
        self.seed_sum += value;
        self.seed_count += 1;
        if self.seed_count == self.period {
            self.current = self.seed_sum / self.period as f64;
            self.ready = true;
        }
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.ready
    }

    pub(crate) fn value(&self) -> f64 {
        self.current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sma_warms_up_then_tracks_window_mean() {
        let mut sma = SmaCore::new(3);
        sma.push(1.0);
        assert!(sma.value().is_nan());
        sma.push(2.0);
        assert!(sma.value().is_nan());
        sma.push(3.0);
        assert_eq!(sma.value(), 2.0);
        sma.push(4.0);
        assert_eq!(sma.value(), 3.0);
        sma.push(5.0);
        assert_eq!(sma.value(), 4.0);
        sma.reset();
        assert!(sma.value().is_nan());
        sma.push(10.0);
        sma.push(20.0);
        sma.push(30.0);
        assert_eq!(sma.value(), 20.0);
    }

    #[test]
    fn ema_seeds_with_sma_and_accepts_period_one() {
        let mut ema = EmaCore::new(3);
        ema.push(1.0);
        ema.push(2.0);
        assert!(!ema.is_ready());
        ema.push(3.0);
        assert!(ema.is_ready());
        assert_eq!(ema.value(), 2.0);
        ema.push(4.0);
        assert_eq!(ema.value(), 3.0);
        ema.push(5.0);
        assert_eq!(ema.value(), 4.0);

        let mut one = EmaCore::new(1);
        one.push(7.0);
        assert_eq!(one.value(), 7.0);
        one.push(9.0);
        assert_eq!(one.value(), 9.0);
    }

    #[test]
    fn wilder_seeds_with_mean_and_smooths_after() {
        let mut wilder = WilderCore::new(4);
        for value in [2.0, 4.0, 6.0] {
            wilder.push(value);
            assert!(!wilder.is_ready());
        }
        wilder.push(8.0);
        assert_eq!(wilder.value(), 5.0);
        wilder.push(9.0);
        assert_eq!(wilder.value(), (5.0 * 3.0 + 9.0) / 4.0);
        wilder.reset();
        assert!(wilder.value().is_nan());
        assert!(!wilder.is_ready());
    }
}
