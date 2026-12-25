//! Volume Weighted Average Price (VWAP).

use ochart_core::ClosedBar;
use ochart_sdk::{
    IndicatorDefinition, IndicatorDescriptor, IndicatorError, IndicatorOutput, InputSpec, PlotKind,
    PlotPlacement, PlotSpec, StudySettings,
};

use super::{IncrementalStudy, run_state};

const MILLIS_PER_UTC_DAY: i64 = 86_400_000;

/// How the VWAP cumulative sums are anchored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VwapAnchor {
    /// Reset cumulative volume and typical-price volume at each UTC midnight.
    UtcDay,
    /// Never reset; accumulate over the whole series.
    Continuous,
}

impl VwapAnchor {
    fn parse(choice: &str) -> Result<Self, IndicatorError> {
        match choice {
            "utc_day" => Ok(Self::UtcDay),
            "continuous" => Ok(Self::Continuous),
            other => Err(IndicatorError::new(format!(
                "unsupported VWAP anchor '{other}'"
            ))),
        }
    }
}

/// Volume Weighted Average Price built-in study.
#[derive(Debug, Clone)]
pub struct Vwap {
    descriptor: IndicatorDescriptor,
}

impl Vwap {
    /// Stable descriptor id of the built-in VWAP study.
    pub const ID: &'static str = "vwap";

    /// Creates the built-in VWAP study with its validated descriptor.
    pub fn new() -> Result<Self, IndicatorError> {
        let descriptor = IndicatorDescriptor::new(
            Self::ID,
            "Volume Weighted Average Price",
            "Cumulative sum of typical price times volume divided by cumulative volume; anchored to UTC days by default.",
            vec![InputSpec::choice(
                "anchor",
                "Anchor",
                "utc_day",
                &["utc_day", "continuous"],
            )?],
            vec![PlotSpec::new(
                "vwap",
                "VWAP",
                PlotPlacement::Overlay,
                PlotKind::Line,
                [156, 39, 176, 255],
            )?],
        )?;
        Ok(Self { descriptor })
    }

    /// Creates an incremental VWAP state after validating `settings`.
    pub fn state(&self, settings: &StudySettings) -> Result<VwapState, IndicatorError> {
        settings.validate(&self.descriptor)?;
        let anchor = VwapAnchor::parse(settings.get_choice("anchor")?)?;
        Ok(VwapState {
            anchor,
            session_day: None,
            cumulative_pv: 0.0,
            cumulative_volume: 0.0,
            current: f64::NAN,
        })
    }
}

impl IndicatorDefinition for Vwap {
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

/// Incremental state of the VWAP study.
#[derive(Debug, Clone)]
pub struct VwapState {
    anchor: VwapAnchor,
    session_day: Option<i64>,
    cumulative_pv: f64,
    cumulative_volume: f64,
    current: f64,
}

impl VwapState {
    /// Typical price `(high + low + close) / 3`.
    fn typical_price(bar: &ClosedBar) -> f64 {
        (bar.high() + bar.low() + bar.close()) / 3.0
    }
}

impl IncrementalStudy for VwapState {
    fn reset(&mut self) {
        self.session_day = None;
        self.cumulative_pv = 0.0;
        self.cumulative_volume = 0.0;
        self.current = f64::NAN;
    }

    fn update(&mut self, bar: &ClosedBar) {
        if self.anchor == VwapAnchor::UtcDay {
            let day = bar.time().div_euclid(MILLIS_PER_UTC_DAY);
            if self.session_day != Some(day) {
                self.session_day = Some(day);
                self.cumulative_pv = 0.0;
                self.cumulative_volume = 0.0;
            }
        }
        let typical = Self::typical_price(bar);
        let volume = bar.volume();
        self.cumulative_pv += typical * volume;
        self.cumulative_volume += volume;
        self.current = if self.cumulative_volume == 0.0 {
            typical
        } else {
            self.cumulative_pv / self.cumulative_volume
        };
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

    fn bar(time: i64, high: f64, low: f64, close: f64, volume: f64) -> ClosedBar {
        ClosedBar::new(time, close, high, low, close, volume).expect("valid bar")
    }

    #[test]
    fn vwap_weights_typical_price_by_volume() {
        let study = Vwap::new().expect("vwap");
        let settings = StudySettings::from_defaults(study.descriptor());
        let bars = [
            bar(0, 12.0, 9.0, 12.0, 1.0),       // typical 11, volume 1
            bar(60_000, 15.0, 12.0, 12.0, 3.0), // typical 13, volume 3
        ];
        let output = study.compute(&bars, &settings).expect("compute");
        let values = output.plot("vwap").expect("plot").values();
        assert_eq!(values[0], 11.0);
        assert_eq!(values[1], (11.0 * 1.0 + 13.0 * 3.0) / 4.0);
    }

    #[test]
    fn vwap_resets_at_utc_day_and_handles_zero_volume() {
        let study = Vwap::new().expect("vwap");
        let settings = StudySettings::from_defaults(study.descriptor());
        let day = MILLIS_PER_UTC_DAY;
        let bars = [
            bar(day - 60_000, 10.0, 10.0, 10.0, 0.0),
            bar(day, 16.0, 14.0, 15.0, 0.0),
        ];
        let output = study.compute(&bars, &settings).expect("compute");
        let values = output.plot("vwap").expect("plot").values();
        // Zero cumulative volume falls back to the current typical price.
        assert_eq!(values[0], 10.0);
        assert_eq!(values[1], 15.0);

        let continuous = settings.clone().with_value(
            "anchor",
            ochart_sdk::InputValue::Choice("continuous".to_owned()),
        );
        let bars = [
            bar(day - 60_000, 10.0, 10.0, 10.0, 2.0),
            bar(day, 16.0, 14.0, 15.0, 2.0),
        ];
        let output = study.compute(&bars, &continuous).expect("compute");
        let values = output.plot("vwap").expect("plot").values();
        assert_eq!(values[0], 10.0);
        assert_eq!(values[1], 12.5);
    }
}
