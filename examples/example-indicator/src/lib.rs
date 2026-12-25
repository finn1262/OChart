//! Worked example of a custom indicator compiled against the OChart SDK beta.
//!
//! [`ExampleRoc`] implements [`ochart_sdk::IndicatorDefinition`]: a Rate of Change study with a
//! configurable lookback `period` and a `percent` toggle (percentage change versus absolute
//! point change). It shows the whole indicator contract in one small crate:
//!
//! * a validated [`IndicatorDescriptor`] (`example-roc`) declaring a typed, bounded integer input,
//!   a boolean input and one line plot drawn in the study's own pane;
//! * a pure `compute` implementation that validates [`StudySettings`], reads only the bars passed
//!   to it (no clock, IO, globals or look-ahead) and emits one value per bar;
//! * warmup positions reported as `NaN` (the first `period` bars);
//! * explicit degenerate cases: in percent mode a zero base close (`close_prev == 0.0`) is reported
//!   as `0.0` because the indicator output contract only allows `NaN` as a leading warmup prefix;
//!   in absolute mode (`percent = false`) the change is simply `close - close_prev`, so a move from
//!   `0.0` to `5.0` reports `5.0`;
//! * the output is checked with [`ochart_sdk::IndicatorOutput::validate`] before it is returned.
//!
//! In OChart v1 extensions are Rust crates compiled into the workspace; no runtime loading,
//! scripting or plugins are supported.
//!
//! ```
//! use example_indicator::ExampleRoc;
//! use ochart_core::ClosedBar;
//! use ochart_sdk::{IndicatorDefinition, InputValue, StudySettings};
//!
//! let study = ExampleRoc::new().expect("descriptor is valid");
//! let settings = StudySettings::from_defaults(study.descriptor())
//!     .with_value("period", InputValue::Int(2));
//! let bars = [
//!     ClosedBar::new(0, 10.0, 10.5, 9.5, 10.0, 1.0).expect("valid bar"),
//!     ClosedBar::new(60_000, 10.0, 11.5, 9.5, 11.0, 1.0).expect("valid bar"),
//!     ClosedBar::new(120_000, 11.0, 12.5, 10.5, 12.0, 1.0).expect("valid bar"),
//! ];
//! let output = study.compute(&bars, &settings).expect("compute succeeds");
//! let roc = output.plot("roc").expect("plot exists").values();
//! assert!(roc[0].is_nan() && roc[1].is_nan());
//! assert!((roc[2] - 20.0).abs() < 1e-12); // (12 - 10) / 10 * 100
//! ```

#![forbid(unsafe_code)]

use ochart_core::ClosedBar;
use ochart_sdk::{
    IndicatorDefinition, IndicatorDescriptor, IndicatorError, IndicatorOutput, InputSpec, PlotKind,
    PlotPlacement, PlotSeries, PlotSpec, StudySettings,
};

/// Stable descriptor id of the example study.
pub const INDICATOR_ID: &str = "example-roc";
/// Plot id emitted by the example study.
pub const PLOT_ID: &str = "roc";

/// Rate of Change study: change of the close versus the close `period` bars earlier.
///
/// With `percent = true` (the default) the plot shows `(close - close_prev) / close_prev * 100`;
/// a zero `close_prev` is then reported as `0.0` because the output contract allows `NaN` only as a
/// leading warmup prefix. With `percent = false` the plot shows the absolute point change
/// `close - close_prev` (a zero base needs no special case there).
#[derive(Debug, Clone)]
pub struct ExampleRoc {
    descriptor: IndicatorDescriptor,
}

impl ExampleRoc {
    /// Creates the example study with its validated descriptor.
    ///
    /// # Errors
    ///
    /// Returns an [`IndicatorError`] only if the built-in descriptor is invalid (covered by unit
    /// tests).
    pub fn new() -> Result<Self, IndicatorError> {
        let descriptor = IndicatorDescriptor::new(
            INDICATOR_ID,
            "Rate of Change (Example)",
            "Change of the close versus the close `period` bars earlier: percent change when              `percent` is on, absolute point change otherwise. First `period` bars are warmup (NaN).",
            vec![
                InputSpec::integer("period", "Lookback period", 14, Some(1), Some(500), Some(1))?,
                InputSpec::boolean("percent", "Percent change", true)?,
            ],
            vec![PlotSpec::new(
                PLOT_ID,
                "ROC",
                PlotPlacement::OwnPane,
                PlotKind::Line,
                [168, 85, 247, 255],
            )?],
        )?;
        Ok(Self { descriptor })
    }
}

impl IndicatorDefinition for ExampleRoc {
    fn descriptor(&self) -> &IndicatorDescriptor {
        &self.descriptor
    }

    fn compute(
        &self,
        bars: &[ClosedBar],
        settings: &StudySettings,
    ) -> Result<IndicatorOutput, IndicatorError> {
        settings.validate(&self.descriptor)?;
        let period_input = settings.get_int("period")?;
        let period = usize::try_from(period_input)
            .map_err(|_| IndicatorError::new("input 'period' must be a positive integer"))?;
        let percent = settings.get_bool("percent")?;

        let mut values = Vec::with_capacity(bars.len());
        for (index, bar) in bars.iter().enumerate() {
            if index < period {
                values.push(f64::NAN);
                continue;
            }
            let previous = bars[index - period].close();
            let change = if percent {
                if previous == 0.0 {
                    // The output contract allows NaN only as a leading warmup prefix, so the
                    // undefined relative change from a zero base is reported as no change.
                    0.0
                } else {
                    (bar.close() - previous) / previous * 100.0
                }
            } else {
                // Absolute point change is always defined, including from a zero base.
                bar.close() - previous
            };
            values.push(change);
        }

        let output = IndicatorOutput::new(vec![PlotSeries::new(PLOT_ID, values)]);
        output.validate(&self.descriptor, bars.len())?;
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochart_sdk::{INDICATOR_CONTRACT_VERSION, InputValue};

    fn bar(index: i64, close: f64) -> ClosedBar {
        ClosedBar::new(index * 60_000, close, close + 0.5, close - 0.5, close, 10.0)
            .expect("valid bar")
    }

    fn closes(values: &[f64]) -> Vec<ClosedBar> {
        values
            .iter()
            .enumerate()
            .map(|(index, close)| bar(index as i64, *close))
            .collect()
    }

    #[test]
    fn descriptor_declares_inputs_plot_and_contract_version() {
        let study = ExampleRoc::new().expect("descriptor");
        let descriptor = study.descriptor();
        assert_eq!(descriptor.id(), INDICATOR_ID);
        assert_eq!(descriptor.contract_version(), INDICATOR_CONTRACT_VERSION);
        assert_eq!(descriptor.inputs().len(), 2);
        assert_eq!(descriptor.inputs()[0].id(), "period");
        assert_eq!(descriptor.inputs()[0].min(), Some(1.0));
        assert_eq!(descriptor.inputs()[0].max(), Some(500.0));
        assert_eq!(descriptor.plots().len(), 1);
        assert_eq!(descriptor.plots()[0].id(), PLOT_ID);
        assert_eq!(descriptor.plots()[0].placement(), PlotPlacement::OwnPane);
        assert_eq!(descriptor.plots()[0].kind(), PlotKind::Line);
    }

    #[test]
    fn percent_change_matches_hand_computed_values() {
        let study = ExampleRoc::new().expect("study");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", InputValue::Int(2));
        let bars = closes(&[10.0, 12.0, 11.0, 15.0, 14.0, 18.0]);
        let output = study.compute(&bars, &settings).expect("compute");
        output
            .validate(study.descriptor(), bars.len())
            .expect("valid output");
        let values = output.plot(PLOT_ID).expect("plot").values();
        assert_eq!(values.len(), 6);
        assert!(values[0].is_nan());
        assert!(values[1].is_nan());
        let expected = [10.0, 25.0, 100.0 * 3.0 / 11.0, 20.0];
        for (actual, expected) in values[2..].iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-12, "{actual} vs {expected}");
        }
    }

    #[test]
    fn absolute_point_change_is_used_when_percent_is_off() {
        let study = ExampleRoc::new().expect("study");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", InputValue::Int(2))
            .with_value("percent", InputValue::Bool(false));
        let bars = closes(&[10.0, 12.0, 11.0, 15.0]);
        let output = study.compute(&bars, &settings).expect("compute");
        let values = output.plot(PLOT_ID).expect("plot").values();
        assert!(values[0].is_nan() && values[1].is_nan());
        assert_eq!(&values[2..], &[1.0, 3.0]);
    }

    #[test]
    fn default_period_warmup_is_nan_then_finite() {
        let study = ExampleRoc::new().expect("study");
        let settings = StudySettings::from_defaults(study.descriptor());
        let bars: Vec<ClosedBar> = (0..30)
            .map(|index| bar(index, 100.0 + index as f64))
            .collect();
        let output = study.compute(&bars, &settings).expect("compute");
        output
            .validate(study.descriptor(), bars.len())
            .expect("valid output");
        let values = output.plot(PLOT_ID).expect("plot").values();
        assert!(values[..14].iter().all(|value| value.is_nan()));
        assert!(values[14..].iter().all(|value| value.is_finite()));
        assert!((values[14] - 14.0).abs() < 1e-12);
    }

    #[test]
    fn empty_input_produces_an_empty_valid_plot() {
        let study = ExampleRoc::new().expect("study");
        let settings = StudySettings::from_defaults(study.descriptor());
        let output = study.compute(&[], &settings).expect("compute");
        output
            .validate(study.descriptor(), 0)
            .expect("valid output");
        assert!(output.plot(PLOT_ID).expect("plot").values().is_empty());
    }

    #[test]
    fn zero_base_percent_change_reports_zero_instead_of_interior_nan() {
        let study = ExampleRoc::new().expect("study");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", InputValue::Int(1));
        let bars = [
            ClosedBar::new(0, 0.0, 0.5, 0.0, 0.0, 1.0).expect("zero bar"),
            bar(1, 5.0),
            bar(2, 6.0),
        ];
        let output = study.compute(&bars, &settings).expect("compute");
        output
            .validate(study.descriptor(), bars.len())
            .expect("valid output");
        let values = output.plot(PLOT_ID).expect("plot").values();
        assert!(values[0].is_nan());
        assert_eq!(values[1], 0.0);
        assert!((values[2] - 20.0).abs() < 1e-12);
    }

    #[test]
    fn zero_base_absolute_change_returns_the_point_difference() {
        let study = ExampleRoc::new().expect("study");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", InputValue::Int(1))
            .with_value("percent", InputValue::Bool(false));
        let bars = [
            ClosedBar::new(0, 0.0, 0.5, 0.0, 0.0, 1.0).expect("zero bar"),
            bar(1, 5.0),
            bar(2, 6.0),
        ];
        let output = study.compute(&bars, &settings).expect("compute");
        output
            .validate(study.descriptor(), bars.len())
            .expect("valid output");
        let values = output.plot(PLOT_ID).expect("plot").values();
        assert!(values[0].is_nan());
        assert_eq!(values[1], 5.0);
        assert_eq!(values[2], 1.0);
    }

    #[test]
    fn invalid_or_missing_settings_are_rejected() {
        let study = ExampleRoc::new().expect("study");
        let bars = closes(&[10.0, 11.0, 12.0]);
        assert!(study.compute(&bars, &StudySettings::new()).is_err());

        let defaults = StudySettings::from_defaults(study.descriptor());
        let zero = defaults.clone().with_value("period", InputValue::Int(0));
        assert!(study.compute(&bars, &zero).is_err());
        let too_large = defaults.clone().with_value("period", InputValue::Int(501));
        assert!(study.compute(&bars, &too_large).is_err());
        let wrong_type = defaults
            .clone()
            .with_value("period", InputValue::Float(5.0));
        assert!(study.compute(&bars, &wrong_type).is_err());
        let wrong_toggle = defaults.with_value("percent", InputValue::Int(1));
        assert!(study.compute(&bars, &wrong_toggle).is_err());
    }

    #[test]
    fn computation_never_reads_future_bars() {
        let study = ExampleRoc::new().expect("study");
        let settings = StudySettings::from_defaults(study.descriptor())
            .with_value("period", InputValue::Int(3));
        let full = closes(&[10.0, 12.0, 11.0, 15.0, 14.0, 18.0, 16.0, 20.0]);
        let prefix = &full[..5];
        let full_output = study.compute(&full, &settings).expect("compute full");
        let prefix_output = study.compute(prefix, &settings).expect("compute prefix");
        let full_values = full_output.plot(PLOT_ID).expect("plot").values();
        let prefix_values = prefix_output.plot(PLOT_ID).expect("plot").values();
        assert_eq!(prefix_values.len(), 5);
        let full_bits: Vec<u64> = full_values[..5]
            .iter()
            .map(|value| value.to_bits())
            .collect();
        let prefix_bits: Vec<u64> = prefix_values.iter().map(|value| value.to_bits()).collect();
        assert_eq!(full_bits, prefix_bits);
    }
}
