//! Relative Strength Index (RSI), Wilder's smoothing.

use ochart_core::ClosedBar;
use ochart_sdk::{
    IndicatorDefinition, IndicatorDescriptor, IndicatorError, IndicatorOutput, InputSpec, PlotKind,
    PlotPlacement, PlotSpec, StudySettings,
};

use super::{IncrementalStudy, run_state, setting_usize};
use crate::primitives::WilderCore;

/// Relative Strength Index built-in study.
#[derive(Debug, Clone)]
pub struct Rsi {
    descriptor: IndicatorDescriptor,
}

impl Rsi {
    /// Stable descriptor id of the built-in RSI study.
    pub const ID: &'static str = "rsi";

    /// Creates the built-in RSI study with its validated descriptor.
    pub fn new() -> Result<Self, IndicatorError> {
        let descriptor = IndicatorDescriptor::new(
            Self::ID,
            "Relative Strength Index",
            "Wilder RSI over close-to-close changes; flat windows return 50, zero average loss returns 100 and zero average gain returns 0.",
            vec![InputSpec::integer(
                "period",
                "Period",
                14,
                Some(1),
                Some(200),
                Some(1),
            )?],
            vec![PlotSpec::new(
                "rsi",
                "RSI",
                PlotPlacement::OwnPane,
                PlotKind::Line,
                [171, 71, 188, 255],
            )?],
        )?;
        Ok(Self { descriptor })
    }

    /// Creates an incremental RSI state after validating `settings`.
    pub fn state(&self, settings: &StudySettings) -> Result<RsiState, IndicatorError> {
        settings.validate(&self.descriptor)?;
        let period = setting_usize(settings, "period")?;
        Ok(RsiState {
            prev_close: None,
            gains: WilderCore::new(period),
            losses: WilderCore::new(period),
            current: f64::NAN,
        })
    }
}

impl IndicatorDefinition for Rsi {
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

/// Incremental state of the RSI study.
#[derive(Debug, Clone)]
pub struct RsiState {
    prev_close: Option<f64>,
    gains: WilderCore,
    losses: WilderCore,
    current: f64,
}

impl RsiState {
    fn from_averages(avg_gain: f64, avg_loss: f64) -> f64 {
        if avg_gain == 0.0 && avg_loss == 0.0 {
            50.0
        } else if avg_loss == 0.0 {
            100.0
        } else if avg_gain == 0.0 {
            0.0
        } else {
            let rs = avg_gain / avg_loss;
            100.0 - 100.0 / (1.0 + rs)
        }
    }
}

impl IncrementalStudy for RsiState {
    fn reset(&mut self) {
        self.prev_close = None;
        self.gains.reset();
        self.losses.reset();
        self.current = f64::NAN;
    }

    fn update(&mut self, bar: &ClosedBar) {
        let close = bar.close();
        if let Some(previous) = self.prev_close {
            let delta = close - previous;
            let gain = if delta > 0.0 { delta } else { 0.0 };
            let loss = if delta < 0.0 { -delta } else { 0.0 };
            self.gains.push(gain);
            self.losses.push(loss);
            self.current = if self.gains.is_ready() && self.losses.is_ready() {
                Self::from_averages(self.gains.value(), self.losses.value())
            } else {
                f64::NAN
            };
        } else {
            self.current = f64::NAN;
        }
        self.prev_close = Some(close);
    }

    fn write_values(&self, out: &mut [f64]) {
        if let Some(slot) = out.first_mut() {
            *slot = self.current;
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
    fn rsi_warmup_and_hand_values() {
        let study = Rsi::new().expect("rsi");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", ochart_sdk::InputValue::Int(3));
        // Changes: +2, +2, -1, +1 -> seed avg gain = (2+2+0)/3? Wait gains over first 3 changes: 2,2,0.
        let bars: Vec<ClosedBar> = [10.0, 12.0, 14.0, 13.0, 14.0]
            .into_iter()
            .enumerate()
            .map(|(index, close)| bar(index as i64, close))
            .collect();
        let output = study.compute(&bars, &settings).expect("compute");
        let values = output.plot("rsi").expect("plot").values();
        assert!(values[0].is_nan());
        assert!(values[1].is_nan());
        assert!(values[2].is_nan());
        // Index 3: first 3 changes (+2,+2,-1): avg_gain = 4/3, avg_loss = 1/3, rs = 4.
        let expected = 100.0 - 100.0 / 5.0;
        assert!((values[3] - expected).abs() < 1e-12);
        // Index 4: Wilder update with change +1: avg_gain=(4/3*2+1)/3=11/9, avg_loss=(1/3*2)/3=2/9, rs=5.5.
        let expected2 = 100.0 - 100.0 / 6.5;
        assert!((values[4] - expected2).abs() < 1e-12);
    }

    #[test]
    fn rsi_flat_window_is_fifty_and_pure_trends_are_extremes() {
        let study = Rsi::new().expect("rsi");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", ochart_sdk::InputValue::Int(2));
        let flat = [bar(0, 5.0), bar(1, 5.0), bar(2, 5.0), bar(3, 5.0)];
        let output = study.compute(&flat, &settings).expect("compute");
        assert_eq!(output.plot("rsi").expect("plot").values()[2], 50.0);
        let up = [bar(0, 1.0), bar(1, 2.0), bar(2, 3.0)];
        let output = study.compute(&up, &settings).expect("compute");
        assert_eq!(output.plot("rsi").expect("plot").values()[2], 100.0);
        let down = [bar(0, 3.0), bar(1, 2.0), bar(2, 1.0)];
        let output = study.compute(&down, &settings).expect("compute");
        assert_eq!(output.plot("rsi").expect("plot").values()[2], 0.0);
    }
}
