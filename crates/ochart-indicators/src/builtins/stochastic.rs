//! Stochastic Oscillator (slow stochastic: smoothed %K and %D).

use std::collections::VecDeque;

use ochart_core::ClosedBar;
use ochart_sdk::{
    IndicatorDefinition, IndicatorDescriptor, IndicatorError, IndicatorOutput, InputSpec, PlotKind,
    PlotPlacement, PlotSpec, StudySettings,
};

use super::{IncrementalStudy, run_state, setting_usize};
use crate::primitives::SmaCore;

/// Stochastic Oscillator built-in study.
#[derive(Debug, Clone)]
pub struct Stochastic {
    descriptor: IndicatorDescriptor,
}

impl Stochastic {
    /// Stable descriptor id of the built-in Stochastic study.
    pub const ID: &'static str = "stochastic";

    /// Creates the built-in Stochastic study with its validated descriptor.
    pub fn new() -> Result<Self, IndicatorError> {
        let descriptor = IndicatorDescriptor::new(
            Self::ID,
            "Stochastic Oscillator",
            "Raw %K locates the close inside the k_period high-low range (50 when the range is flat), smoothed by a k_smooth SMA and followed by a d_period SMA signal line.",
            vec![
                InputSpec::integer("k_period", "K period", 14, Some(1), Some(200), Some(1))?,
                InputSpec::integer("k_smooth", "K smoothing", 3, Some(1), Some(50), Some(1))?,
                InputSpec::integer("d_period", "D period", 3, Some(1), Some(50), Some(1))?,
            ],
            vec![
                PlotSpec::new(
                    "k",
                    "%K",
                    PlotPlacement::OwnPane,
                    PlotKind::Line,
                    [33, 150, 243, 255],
                )?,
                PlotSpec::new(
                    "d",
                    "%D",
                    PlotPlacement::OwnPane,
                    PlotKind::Line,
                    [255, 152, 0, 255],
                )?,
            ],
        )?;
        Ok(Self { descriptor })
    }

    /// Creates an incremental Stochastic state after validating `settings`.
    pub fn state(&self, settings: &StudySettings) -> Result<StochasticState, IndicatorError> {
        settings.validate(&self.descriptor)?;
        let k_period = setting_usize(settings, "k_period")?;
        let k_smooth = setting_usize(settings, "k_smooth")?;
        let d_period = setting_usize(settings, "d_period")?;
        Ok(StochasticState {
            k_period,
            highs: VecDeque::with_capacity(k_period),
            lows: VecDeque::with_capacity(k_period),
            k_smoothing: SmaCore::new(k_smooth),
            d_smoothing: SmaCore::new(d_period),
            k_value: f64::NAN,
            d_value: f64::NAN,
        })
    }
}

impl IndicatorDefinition for Stochastic {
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

/// Incremental state of the Stochastic study.
#[derive(Debug, Clone)]
pub struct StochasticState {
    k_period: usize,
    highs: VecDeque<f64>,
    lows: VecDeque<f64>,
    k_smoothing: SmaCore,
    d_smoothing: SmaCore,
    k_value: f64,
    d_value: f64,
}

impl IncrementalStudy for StochasticState {
    fn reset(&mut self) {
        self.highs.clear();
        self.lows.clear();
        self.k_smoothing.reset();
        self.d_smoothing.reset();
        self.k_value = f64::NAN;
        self.d_value = f64::NAN;
    }

    fn update(&mut self, bar: &ClosedBar) {
        self.highs.push_back(bar.high());
        self.lows.push_back(bar.low());
        if self.highs.len() > self.k_period {
            let _ = self.highs.pop_front();
            let _ = self.lows.pop_front();
        }
        if self.highs.len() < self.k_period {
            self.k_value = f64::NAN;
            self.d_value = f64::NAN;
            return;
        }
        let highest = self.highs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let lowest = self.lows.iter().copied().fold(f64::INFINITY, f64::min);
        let raw_k = if highest == lowest {
            50.0
        } else {
            100.0 * (bar.close() - lowest) / (highest - lowest)
        };
        self.k_smoothing.push(raw_k);
        self.k_value = self.k_smoothing.value();
        if self.k_value.is_finite() {
            self.d_smoothing.push(self.k_value);
            self.d_value = self.d_smoothing.value();
        } else {
            self.d_value = f64::NAN;
        }
    }

    fn write_values(&self, out: &mut [f64]) {
        if out.len() >= 2 {
            out[0] = self.k_value;
            out[1] = self.d_value;
        }
    }

    fn snapshot(&self) -> Box<dyn IncrementalStudy> {
        Box::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(index: i64, high: f64, low: f64, close: f64) -> ClosedBar {
        ClosedBar::new(index * 60_000, close, high, low, close, 1.0).expect("valid bar")
    }

    #[test]
    fn stochastic_hand_values_and_flat_range() {
        let study = Stochastic::new().expect("stochastic");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("k_period", ochart_sdk::InputValue::Int(3))
            .with_value("k_smooth", ochart_sdk::InputValue::Int(1))
            .with_value("d_period", ochart_sdk::InputValue::Int(2));
        // Window of 3 bars: highs 10,12,14; lows 8,9,10; last close 13.
        let bars = [
            bar(0, 10.0, 8.0, 9.0),
            bar(1, 12.0, 9.0, 11.0),
            bar(2, 14.0, 10.0, 13.0),
            bar(3, 15.0, 11.0, 14.0),
        ];
        let output = study.compute(&bars, &settings).expect("compute");
        let k = output.plot("k").expect("k").values();
        let d = output.plot("d").expect("d").values();
        assert!(k[1].is_nan());
        // Index 2: (13 - 8) / (14 - 8) * 100 = 83.333...
        assert!((k[2] - 100.0 * 5.0 / 6.0).abs() < 1e-12);
        assert!(d[2].is_nan());
        // Index 3 window highs 12,14,15 lows 9,10,11 close 14 -> (14-9)/(15-9)*100 = 83.333...
        assert!((k[3] - 100.0 * 5.0 / 6.0).abs() < 1e-12);
        assert!((d[3] - k[3]).abs() < 1e-12);
    }

    #[test]
    fn stochastic_flat_range_is_fifty() {
        let study = Stochastic::new().expect("stochastic");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("k_period", ochart_sdk::InputValue::Int(2))
            .with_value("k_smooth", ochart_sdk::InputValue::Int(1))
            .with_value("d_period", ochart_sdk::InputValue::Int(1));
        let bars = [bar(0, 5.0, 5.0, 5.0), bar(1, 5.0, 5.0, 5.0)];
        let output = study.compute(&bars, &settings).expect("compute");
        assert_eq!(output.plot("k").expect("k").values()[1], 50.0);
        assert_eq!(output.plot("d").expect("d").values()[1], 50.0);
    }
}
