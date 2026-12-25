//! Exponential Moving Average (EMA).

use ochart_core::ClosedBar;
use ochart_sdk::{
    IndicatorDefinition, IndicatorDescriptor, IndicatorError, IndicatorOutput, InputSpec, PlotKind,
    PlotPlacement, PlotSpec, StudySettings,
};

use super::{IncrementalStudy, run_state, setting_usize};
use crate::primitives::EmaCore;

/// Exponential Moving Average built-in study.
#[derive(Debug, Clone)]
pub struct Ema {
    descriptor: IndicatorDescriptor,
}

impl Ema {
    /// Stable descriptor id of the built-in EMA study.
    pub const ID: &'static str = "ema";

    /// Creates the built-in EMA study with its validated descriptor.
    pub fn new() -> Result<Self, IndicatorError> {
        let descriptor = IndicatorDescriptor::new(
            Self::ID,
            "Exponential Moving Average",
            "EMA of the close with alpha = 2 / (period + 1), seeded with the simple mean of the first period closes.",
            vec![InputSpec::integer(
                "period",
                "Period",
                20,
                Some(1),
                Some(500),
                Some(1),
            )?],
            vec![PlotSpec::new(
                "ema",
                "EMA",
                PlotPlacement::Overlay,
                PlotKind::Line,
                [255, 152, 0, 255],
            )?],
        )?;
        Ok(Self { descriptor })
    }

    /// Creates an incremental EMA state after validating `settings`.
    pub fn state(&self, settings: &StudySettings) -> Result<EmaState, IndicatorError> {
        settings.validate(&self.descriptor)?;
        let period = setting_usize(settings, "period")?;
        Ok(EmaState {
            core: EmaCore::new(period),
        })
    }
}

impl IndicatorDefinition for Ema {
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

/// Incremental state of the EMA study.
#[derive(Debug, Clone)]
pub struct EmaState {
    core: EmaCore,
}

impl IncrementalStudy for EmaState {
    fn reset(&mut self) {
        self.core.reset();
    }

    fn update(&mut self, bar: &ClosedBar) {
        self.core.push(bar.close());
    }

    fn write_values(&self, out: &mut [f64]) {
        if let Some(slot) = out.first_mut() {
            *slot = self.core.value();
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
        ClosedBar::new(index * 60_000, close, close + 1.0, close - 1.0, close, 10.0)
            .expect("valid bar")
    }

    #[test]
    fn ema_seeds_with_sma_and_then_smooths() {
        let study = Ema::new().expect("ema");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", ochart_sdk::InputValue::Int(3));
        let bars = [
            bar(0, 1.0),
            bar(1, 2.0),
            bar(2, 3.0),
            bar(3, 4.0),
            bar(4, 5.0),
        ];
        let output = study.compute(&bars, &settings).expect("compute");
        let values = output.plot("ema").expect("plot").values();
        // alpha = 0.5, seed = mean(1,2,3) = 2 at index 2.
        assert!(values[0].is_nan());
        assert!(values[1].is_nan());
        assert_eq!(&values[2..], &[2.0, 3.0, 4.0]);
    }

    #[test]
    fn ema_period_one_tracks_close() {
        let study = Ema::new().expect("ema");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", ochart_sdk::InputValue::Int(1));
        let bars = [bar(0, 7.0), bar(1, 9.0), bar(2, 5.0)];
        let output = study.compute(&bars, &settings).expect("compute");
        assert_eq!(output.plot("ema").expect("plot").values(), &[7.0, 9.0, 5.0]);
    }
}
