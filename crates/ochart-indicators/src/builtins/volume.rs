//! Volume histogram with a simple moving average overlay.

use ochart_core::ClosedBar;
use ochart_sdk::{
    IndicatorDefinition, IndicatorDescriptor, IndicatorError, IndicatorOutput, InputSpec, PlotKind,
    PlotPlacement, PlotSpec, StudySettings,
};

use super::{IncrementalStudy, run_state, setting_usize};
use crate::primitives::SmaCore;

/// Volume built-in study: bar volume histogram plus an optional simple moving average line.
#[derive(Debug, Clone)]
pub struct Volume {
    descriptor: IndicatorDescriptor,
}

impl Volume {
    /// Stable descriptor id of the built-in Volume study.
    pub const ID: &'static str = "volume";

    /// Creates the built-in Volume study with its validated descriptor.
    pub fn new() -> Result<Self, IndicatorError> {
        let descriptor = IndicatorDescriptor::new(
            Self::ID,
            "Volume",
            "Bar volume histogram with a simple moving average of volume over ma_period bars.",
            vec![InputSpec::integer(
                "ma_period",
                "MA period",
                20,
                Some(1),
                Some(500),
                Some(1),
            )?],
            vec![
                PlotSpec::new(
                    "volume",
                    "Volume",
                    PlotPlacement::OwnPane,
                    PlotKind::Histogram,
                    [38, 166, 154, 255],
                )?,
                PlotSpec::new(
                    "volume_ma",
                    "Volume MA",
                    PlotPlacement::OwnPane,
                    PlotKind::Line,
                    [255, 193, 7, 255],
                )?,
            ],
        )?;
        Ok(Self { descriptor })
    }

    /// Creates an incremental Volume state after validating `settings`.
    pub fn state(&self, settings: &StudySettings) -> Result<VolumeState, IndicatorError> {
        settings.validate(&self.descriptor)?;
        let ma_period = setting_usize(settings, "ma_period")?;
        Ok(VolumeState {
            volume: 0.0,
            average: SmaCore::new(ma_period),
        })
    }
}

impl IndicatorDefinition for Volume {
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

/// Incremental state of the Volume study.
#[derive(Debug, Clone)]
pub struct VolumeState {
    volume: f64,
    average: SmaCore,
}

impl IncrementalStudy for VolumeState {
    fn reset(&mut self) {
        self.volume = 0.0;
        self.average.reset();
    }

    fn update(&mut self, bar: &ClosedBar) {
        self.volume = bar.volume();
        self.average.push(self.volume);
    }

    fn write_values(&self, out: &mut [f64]) {
        if out.len() >= 2 {
            out[0] = self.volume;
            out[1] = self.average.value();
        }
    }

    fn snapshot(&self) -> Box<dyn IncrementalStudy> {
        Box::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(index: i64, volume: f64) -> ClosedBar {
        ClosedBar::new(index * 60_000, 10.0, 11.0, 9.0, 10.0, volume).expect("valid bar")
    }

    #[test]
    fn volume_histogram_and_average_warmup() {
        let study = Volume::new().expect("volume");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("ma_period", ochart_sdk::InputValue::Int(3));
        let bars = [bar(0, 0.0), bar(1, 3.0), bar(2, 6.0), bar(3, 9.0)];
        let output = study.compute(&bars, &settings).expect("compute");
        let volume = output.plot("volume").expect("volume").values();
        let average = output.plot("volume_ma").expect("ma").values();
        assert_eq!(volume, &[0.0, 3.0, 6.0, 9.0]);
        assert!(average[0].is_nan());
        assert!(average[1].is_nan());
        assert_eq!(&average[2..], &[3.0, 6.0]);
    }
}
