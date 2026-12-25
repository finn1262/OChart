//! Simple Moving Average (SMA).

use ochart_core::ClosedBar;
use ochart_sdk::{
    IndicatorDefinition, IndicatorDescriptor, IndicatorError, IndicatorOutput, InputSpec, PlotKind,
    PlotPlacement, PlotSpec, StudySettings,
};

use super::{IncrementalStudy, run_state, setting_usize};
use crate::primitives::SmaCore;

/// Simple Moving Average built-in study.
#[derive(Debug, Clone)]
pub struct Sma {
    descriptor: IndicatorDescriptor,
}

impl Sma {
    /// Stable descriptor id of the built-in SMA study.
    pub const ID: &'static str = "sma";

    /// Creates the built-in SMA study with its validated descriptor.
    pub fn new() -> Result<Self, IndicatorError> {
        let descriptor = IndicatorDescriptor::new(
            Self::ID,
            "Simple Moving Average",
            "Arithmetic mean of the close price over the last `period` closed bars.",
            vec![InputSpec::integer(
                "period",
                "Period",
                20,
                Some(1),
                Some(500),
                Some(1),
            )?],
            vec![PlotSpec::new(
                "sma",
                "SMA",
                PlotPlacement::Overlay,
                PlotKind::Line,
                [33, 150, 243, 255],
            )?],
        )?;
        Ok(Self { descriptor })
    }

    /// Creates an incremental SMA state after validating `settings`.
    pub fn state(&self, settings: &StudySettings) -> Result<SmaState, IndicatorError> {
        settings.validate(&self.descriptor)?;
        let period = setting_usize(settings, "period")?;
        Ok(SmaState {
            core: SmaCore::new(period),
        })
    }
}

impl IndicatorDefinition for Sma {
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

/// Incremental state of the SMA study: one rolling window over closes.
#[derive(Debug, Clone)]
pub struct SmaState {
    core: SmaCore,
}

impl IncrementalStudy for SmaState {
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
    fn sma_matches_hand_computed_values() {
        let study = Sma::new().expect("sma");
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
        output
            .validate(study.descriptor(), bars.len())
            .expect("valid output");
        let values = output.plot("sma").expect("plot").values();
        assert!(values[0].is_nan());
        assert!(values[1].is_nan());
        assert_eq!(&values[2..], &[2.0, 3.0, 4.0]);
    }

    #[test]
    fn sma_rejects_invalid_settings() {
        let study = Sma::new().expect("sma");
        let defaults = StudySettings::from_defaults(study.descriptor());
        let zero = defaults
            .clone()
            .with_value("period", ochart_sdk::InputValue::Int(0));
        assert!(study.compute(&[], &zero).is_err());
        let too_large = defaults.with_value("period", ochart_sdk::InputValue::Int(501));
        assert!(study.compute(&[], &too_large).is_err());
        let empty = StudySettings::new();
        assert!(study.compute(&[], &empty).is_err());
    }

    #[test]
    fn sma_state_reset_and_snapshot_are_independent() {
        let study = Sma::new().expect("sma");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", ochart_sdk::InputValue::Int(2));
        let mut state = study.state(&settings).expect("state");
        state.update(&bar(0, 2.0));
        state.update(&bar(1, 4.0));
        let mut copy = state.snapshot();
        let mut values = [0.0];
        state.write_values(&mut values);
        assert_eq!(values, [3.0]);
        copy.update(&bar(2, 10.0));
        copy.write_values(&mut values);
        assert_eq!(values, [7.0]);
        state.write_values(&mut values);
        assert_eq!(values, [3.0]);
        state.reset();
        state.write_values(&mut values);
        assert!(values[0].is_nan());
    }
}
