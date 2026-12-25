//! Average True Range (ATR), Wilder's smoothing.

use ochart_core::ClosedBar;
use ochart_sdk::{
    IndicatorDefinition, IndicatorDescriptor, IndicatorError, IndicatorOutput, InputSpec, PlotKind,
    PlotPlacement, PlotSpec, StudySettings,
};

use super::{IncrementalStudy, max3, run_state, setting_usize};
use crate::primitives::WilderCore;

/// Average True Range built-in study.
#[derive(Debug, Clone)]
pub struct Atr {
    descriptor: IndicatorDescriptor,
}

impl Atr {
    /// Stable descriptor id of the built-in ATR study.
    pub const ID: &'static str = "atr";

    /// Creates the built-in ATR study with its validated descriptor.
    pub fn new() -> Result<Self, IndicatorError> {
        let descriptor = IndicatorDescriptor::new(
            Self::ID,
            "Average True Range",
            "Wilder-smoothed true range; the first bar contributes high minus low and later bars include gaps from the previous close.",
            vec![InputSpec::integer(
                "period",
                "Period",
                14,
                Some(1),
                Some(200),
                Some(1),
            )?],
            vec![PlotSpec::new(
                "atr",
                "ATR",
                PlotPlacement::OwnPane,
                PlotKind::Line,
                [0, 188, 212, 255],
            )?],
        )?;
        Ok(Self { descriptor })
    }

    /// Creates an incremental ATR state after validating `settings`.
    pub fn state(&self, settings: &StudySettings) -> Result<AtrState, IndicatorError> {
        settings.validate(&self.descriptor)?;
        let period = setting_usize(settings, "period")?;
        Ok(AtrState {
            prev_close: None,
            true_range: WilderCore::new(period),
            current: f64::NAN,
        })
    }
}

impl IndicatorDefinition for Atr {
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

/// Incremental state of the ATR study.
#[derive(Debug, Clone)]
pub struct AtrState {
    prev_close: Option<f64>,
    true_range: WilderCore,
    current: f64,
}

impl IncrementalStudy for AtrState {
    fn reset(&mut self) {
        self.prev_close = None;
        self.true_range.reset();
        self.current = f64::NAN;
    }

    fn update(&mut self, bar: &ClosedBar) {
        let true_range = match self.prev_close {
            Some(previous) => max3(
                bar.high() - bar.low(),
                (bar.high() - previous).abs(),
                (bar.low() - previous).abs(),
            ),
            None => bar.high() - bar.low(),
        };
        self.prev_close = Some(bar.close());
        self.true_range.push(true_range);
        self.current = self.true_range.value();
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

    fn bar(index: i64, high: f64, low: f64, close: f64) -> ClosedBar {
        ClosedBar::new(index * 60_000, close, high, low, close, 1.0).expect("valid bar")
    }

    #[test]
    fn atr_hand_values_include_gaps() {
        let study = Atr::new().expect("atr");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", ochart_sdk::InputValue::Int(2));
        // TR0 = 10-8 = 2; close0 = 9.
        // Bar1 high=12 low=11 close=11.5: TR = max(1, |12-9|=3, |11-9|=2) = 3.
        // Bar2 high=11 low=10 close=10.5: TR = max(1, |11-11.5|=0.5, |10-11.5|=1.5) = 1.5.
        let bars = [
            bar(0, 10.0, 8.0, 9.0),
            bar(1, 12.0, 11.0, 11.5),
            bar(2, 11.0, 10.0, 10.5),
        ];
        let output = study.compute(&bars, &settings).expect("compute");
        let values = output.plot("atr").expect("plot").values();
        assert!(values[0].is_nan());
        assert_eq!(values[1], 2.5);
        assert_eq!(values[2], (2.5 + 1.5) / 2.0);
    }

    #[test]
    fn atr_flat_prices_are_zero() {
        let study = Atr::new().expect("atr");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", ochart_sdk::InputValue::Int(2));
        let bars = [bar(0, 5.0, 5.0, 5.0), bar(1, 5.0, 5.0, 5.0)];
        let output = study.compute(&bars, &settings).expect("compute");
        assert_eq!(output.plot("atr").expect("plot").values()[1], 0.0);
    }
}
