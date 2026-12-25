//! Bollinger Bands.

use std::collections::VecDeque;

use ochart_core::ClosedBar;
use ochart_sdk::{
    IndicatorDefinition, IndicatorDescriptor, IndicatorError, IndicatorOutput, InputSpec, PlotKind,
    PlotPlacement, PlotSpec, StudySettings,
};

use super::{IncrementalStudy, run_state, setting_usize};

/// Bollinger Bands built-in study: SMA middle band plus population-standard-deviation envelopes.
#[derive(Debug, Clone)]
pub struct BollingerBands {
    descriptor: IndicatorDescriptor,
}

impl BollingerBands {
    /// Stable descriptor id of the built-in Bollinger Bands study.
    pub const ID: &'static str = "bollinger";

    /// Creates the built-in Bollinger Bands study with its validated descriptor.
    pub fn new() -> Result<Self, IndicatorError> {
        let descriptor = IndicatorDescriptor::new(
            Self::ID,
            "Bollinger Bands",
            "Middle band is the simple moving average of the close; upper and lower bands sit multiplier population standard deviations away.",
            vec![
                InputSpec::integer("period", "Period", 20, Some(2), Some(500), Some(1))?,
                InputSpec::float(
                    "multiplier",
                    "Standard deviation multiplier",
                    2.0,
                    Some(0.1),
                    Some(10.0),
                    Some(0.1),
                )?,
            ],
            vec![
                PlotSpec::new(
                    "middle",
                    "Middle",
                    PlotPlacement::Overlay,
                    PlotKind::Line,
                    [255, 193, 7, 255],
                )?,
                PlotSpec::new(
                    "upper",
                    "Upper",
                    PlotPlacement::Overlay,
                    PlotKind::Line,
                    [33, 150, 243, 255],
                )?,
                PlotSpec::new(
                    "lower",
                    "Lower",
                    PlotPlacement::Overlay,
                    PlotKind::Line,
                    [33, 150, 243, 255],
                )?,
            ],
        )?;
        Ok(Self { descriptor })
    }

    /// Creates an incremental Bollinger state after validating `settings`.
    pub fn state(&self, settings: &StudySettings) -> Result<BollingerState, IndicatorError> {
        settings.validate(&self.descriptor)?;
        let period = setting_usize(settings, "period")?;
        let multiplier = settings.get_f64("multiplier")?;
        Ok(BollingerState {
            period,
            multiplier,
            window: VecDeque::with_capacity(period),
            middle: f64::NAN,
            upper: f64::NAN,
            lower: f64::NAN,
        })
    }
}

impl IndicatorDefinition for BollingerBands {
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

/// Incremental state of the Bollinger Bands study.
#[derive(Debug, Clone)]
pub struct BollingerState {
    period: usize,
    multiplier: f64,
    window: VecDeque<f64>,
    middle: f64,
    upper: f64,
    lower: f64,
}

impl IncrementalStudy for BollingerState {
    fn reset(&mut self) {
        self.window.clear();
        self.middle = f64::NAN;
        self.upper = f64::NAN;
        self.lower = f64::NAN;
    }

    fn update(&mut self, bar: &ClosedBar) {
        self.window.push_back(bar.close());
        if self.window.len() > self.period
            && let Some(oldest) = self.window.pop_front()
        {
            let _ = oldest;
        }
        if self.window.len() < self.period {
            self.middle = f64::NAN;
            self.upper = f64::NAN;
            self.lower = f64::NAN;
            return;
        }
        let count = self.period as f64;
        let mean = self.window.iter().sum::<f64>() / count;
        let variance = self
            .window
            .iter()
            .map(|value| {
                let deviation = value - mean;
                deviation * deviation
            })
            .sum::<f64>()
            / count;
        let deviation = variance.max(0.0).sqrt();
        self.middle = mean;
        self.upper = mean + self.multiplier * deviation;
        self.lower = mean - self.multiplier * deviation;
    }

    fn write_values(&self, out: &mut [f64]) {
        if out.len() >= 3 {
            out[0] = self.middle;
            out[1] = self.upper;
            out[2] = self.lower;
        }
    }

    fn snapshot(&self) -> Box<dyn IncrementalStudy> {
        Box::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(index: i64, close: f64) -> ClosedBar {
        ClosedBar::new(index * 60_000, close, close, close, close, 1.0).expect("valid bar")
    }

    #[test]
    fn bollinger_matches_hand_computed_bands() {
        let study = BollingerBands::new().expect("bollinger");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", ochart_sdk::InputValue::Int(4))
            .with_value("multiplier", ochart_sdk::InputValue::Float(2.0));
        // Closes 2,4,4,4,5,5,7,9 -> last window 5,5,7,9 mean 6.5, population variance 4.25? compute
        let bars: Vec<ClosedBar> = [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]
            .into_iter()
            .enumerate()
            .map(|(index, close)| bar(index as i64, close))
            .collect();
        let output = study.compute(&bars, &settings).expect("compute");
        let middle = output.plot("middle").expect("middle").values();
        let upper = output.plot("upper").expect("upper").values();
        let lower = output.plot("lower").expect("lower").values();
        assert!(middle[2].is_nan());
        assert_eq!(&middle[3..], &[3.5, 4.25, 4.5, 5.25, 6.5]);
        // Window at index 3 is [2,4,4,4]: mean 3.5, population variance 0.75, std = sqrt(0.75).
        let std = 0.75_f64.sqrt();
        assert!((upper[3] - (3.5 + 2.0 * std)).abs() < 1e-12);
        assert!((lower[3] - (3.5 - 2.0 * std)).abs() < 1e-12);
    }

    #[test]
    fn bollinger_flat_window_collapses_bands_to_middle() {
        let study = BollingerBands::new().expect("bollinger");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", ochart_sdk::InputValue::Int(3));
        let bars = [bar(0, 5.0), bar(1, 5.0), bar(2, 5.0)];
        let output = study.compute(&bars, &settings).expect("compute");
        assert_eq!(output.plot("middle").expect("middle").values()[2], 5.0);
        assert_eq!(output.plot("upper").expect("upper").values()[2], 5.0);
        assert_eq!(output.plot("lower").expect("lower").values()[2], 5.0);
    }
}
