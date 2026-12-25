//! Moving Average Convergence Divergence (MACD).

use ochart_core::ClosedBar;
use ochart_sdk::{
    IndicatorDefinition, IndicatorDescriptor, IndicatorError, IndicatorOutput, InputSpec, PlotKind,
    PlotPlacement, PlotSpec, StudySettings,
};

use super::{IncrementalStudy, run_state, setting_usize};
use crate::primitives::EmaCore;

/// MACD built-in study: fast EMA minus slow EMA, signal EMA of the MACD line and histogram.
#[derive(Debug, Clone)]
pub struct Macd {
    descriptor: IndicatorDescriptor,
}

impl Macd {
    /// Stable descriptor id of the built-in MACD study.
    pub const ID: &'static str = "macd";

    /// Creates the built-in MACD study with its validated descriptor.
    pub fn new() -> Result<Self, IndicatorError> {
        let descriptor = IndicatorDescriptor::new(
            Self::ID,
            "MACD",
            "Fast EMA minus slow EMA (both seeded with simple means), a signal EMA of the MACD line and the MACD minus signal histogram.",
            vec![
                InputSpec::integer(
                    "fast_period",
                    "Fast period",
                    12,
                    Some(1),
                    Some(200),
                    Some(1),
                )?,
                InputSpec::integer(
                    "slow_period",
                    "Slow period",
                    26,
                    Some(2),
                    Some(500),
                    Some(1),
                )?,
                InputSpec::integer(
                    "signal_period",
                    "Signal period",
                    9,
                    Some(1),
                    Some(200),
                    Some(1),
                )?,
            ],
            vec![
                PlotSpec::new(
                    "macd",
                    "MACD",
                    PlotPlacement::OwnPane,
                    PlotKind::Line,
                    [33, 150, 243, 255],
                )?,
                PlotSpec::new(
                    "signal",
                    "Signal",
                    PlotPlacement::OwnPane,
                    PlotKind::Line,
                    [255, 152, 0, 255],
                )?,
                PlotSpec::new(
                    "histogram",
                    "Histogram",
                    PlotPlacement::OwnPane,
                    PlotKind::Histogram,
                    [76, 175, 80, 255],
                )?,
            ],
        )?;
        Ok(Self { descriptor })
    }

    /// Creates an incremental MACD state after validating `settings` and cross-input rules.
    pub fn state(&self, settings: &StudySettings) -> Result<MacdState, IndicatorError> {
        settings.validate(&self.descriptor)?;
        let fast = setting_usize(settings, "fast_period")?;
        let slow = setting_usize(settings, "slow_period")?;
        let signal = setting_usize(settings, "signal_period")?;
        if fast >= slow {
            return Err(IndicatorError::new(
                "MACD fast_period must be smaller than slow_period",
            ));
        }
        Ok(MacdState {
            fast: EmaCore::new(fast),
            slow: EmaCore::new(slow),
            signal: EmaCore::new(signal),
            macd: f64::NAN,
            signal_value: f64::NAN,
            histogram: f64::NAN,
        })
    }
}

impl IndicatorDefinition for Macd {
    fn descriptor(&self) -> &IndicatorDescriptor {
        &self.descriptor
    }

    fn compute(
        &self,
        bars: &[ClosedBar],
        settings: &StudySettings,
    ) -> Result<IndicatorOutput, IndicatorError> {
        let state = self.state(settings)?;
        Ok(run_state(&self.descriptor, bars, Box::new(state)))
    }
}

/// Incremental state of the MACD study.
#[derive(Debug, Clone)]
pub struct MacdState {
    fast: EmaCore,
    slow: EmaCore,
    signal: EmaCore,
    macd: f64,
    signal_value: f64,
    histogram: f64,
}

impl IncrementalStudy for MacdState {
    fn reset(&mut self) {
        self.fast.reset();
        self.slow.reset();
        self.signal.reset();
        self.macd = f64::NAN;
        self.signal_value = f64::NAN;
        self.histogram = f64::NAN;
    }

    fn update(&mut self, bar: &ClosedBar) {
        let close = bar.close();
        self.fast.push(close);
        self.slow.push(close);
        if self.fast.is_ready() && self.slow.is_ready() {
            let macd = self.fast.value() - self.slow.value();
            self.macd = macd;
            self.signal.push(macd);
            if self.signal.is_ready() {
                self.signal_value = self.signal.value();
                self.histogram = macd - self.signal_value;
            } else {
                self.signal_value = f64::NAN;
                self.histogram = f64::NAN;
            }
        } else {
            self.macd = f64::NAN;
            self.signal_value = f64::NAN;
            self.histogram = f64::NAN;
        }
    }

    fn write_values(&self, out: &mut [f64]) {
        if out.len() >= 3 {
            out[0] = self.macd;
            out[1] = self.signal_value;
            out[2] = self.histogram;
        }
    }

    fn snapshot(&self) -> Box<dyn IncrementalStudy> {
        Box::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bars_from(closes: &[f64]) -> Vec<ClosedBar> {
        closes
            .iter()
            .enumerate()
            .map(|(index, close)| {
                ClosedBar::new(index as i64 * 60_000, *close, *close, *close, *close, 1.0)
                    .expect("valid bar")
            })
            .collect()
    }

    #[test]
    fn macd_warmup_and_cross_input_validation() {
        let study = Macd::new().expect("macd");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("fast_period", ochart_sdk::InputValue::Int(2))
            .with_value("slow_period", ochart_sdk::InputValue::Int(4))
            .with_value("signal_period", ochart_sdk::InputValue::Int(2));
        let closes = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0];
        let bars = bars_from(&closes);
        let output = study.compute(&bars, &settings).expect("compute");
        let macd = output.plot("macd").expect("macd").values();
        let signal = output.plot("signal").expect("signal").values();
        let hist = output.plot("histogram").expect("histogram").values();
        // Slow EMA(4) first ready at index 3, signal EMA(2) of MACD first ready at index 4.
        assert!(macd[2].is_nan());
        assert!(macd[3].is_finite());
        assert!(signal[3].is_nan());
        assert!(signal[4].is_finite());
        assert!(hist[3].is_nan());
        assert!((hist[4] - (macd[4] - signal[4])).abs() < 1e-12);

        // Fast EMA(2): seed mean(1,2)=1.5 at idx1; idx2 2.5; idx3 3.5; idx4 4.5 ...
        // Slow EMA(4): seed mean(1..4)=2.5 at idx3; idx4 = 2.5 + 0.4*(5-2.5) = 3.5.
        // MACD is 0 for a constant-slope ramp once seeded? fast=3.5 (idx3) slow=2.5 -> 1.
        assert!((macd[3] - 1.0).abs() < 1e-12);

        let invalid = settings.with_value("fast_period", ochart_sdk::InputValue::Int(4));
        assert!(study.compute(&bars, &invalid).is_err());
    }
}
