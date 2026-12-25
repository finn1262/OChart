//! Built-in studies implementing the [`IndicatorDefinition`] contract with incremental states.
//!
//! Nine studies ship in v1: SMA, EMA, VWAP, Bollinger Bands, RSI, MACD, ATR, Stochastic and
//! Volume. Every study validates settings against its descriptor, defines a deterministic
//! incremental state machine over closed bars ([`IncrementalStudy`]) and computes batch results
//! through that same state so incremental and batch outputs are identical. Formulas, warmup and
//! degenerate-case rules are documented in `docs/studies.md`.

mod atr;
mod bollinger;
mod ema;
mod macd;
mod rsi;
mod sma;
mod stochastic;
mod volume;
mod vwap;

use std::collections::BTreeMap;

use ochart_core::ClosedBar;
use ochart_sdk::{
    IndicatorDefinition, IndicatorDescriptor, IndicatorError, IndicatorOutput, PlotSeries,
    StudySettings,
};

pub use atr::{Atr, AtrState};
pub use bollinger::{BollingerBands, BollingerState};
pub use ema::{Ema, EmaState};
pub use macd::{Macd, MacdState};
pub use rsi::{Rsi, RsiState};
pub use sma::{Sma, SmaState};
pub use stochastic::{Stochastic, StochasticState};
pub use volume::{Volume, VolumeState};
pub use vwap::{Vwap, VwapAnchor, VwapState};

/// Incremental state machine for a built-in study over closed bars.
///
/// One [`Self::update`] call consumes exactly one newly closed bar. `write_values` reports one
/// value per descriptor plot in descriptor plot order (NaN during warmup). States never read bars
/// other than the one passed to `update`, never use globals, clocks or IO, and
/// [`Self::snapshot`] returns an independent copy used for provisional forming-bar previews.
pub trait IncrementalStudy: Send {
    /// Restores the initial state while keeping the configured settings.
    fn reset(&mut self);

    /// Consumes one closed bar.
    fn update(&mut self, bar: &ClosedBar);

    /// Writes the current value of every descriptor plot into `out` (in plot order).
    fn write_values(&self, out: &mut [f64]);

    /// Creates an independent copy of this state.
    fn snapshot(&self) -> Box<dyn IncrementalStudy>;
}

/// Runs `state` across `bars`, collecting one output series per descriptor plot.
pub(crate) fn run_state(
    descriptor: &IndicatorDescriptor,
    bars: &[ClosedBar],
    mut state: Box<dyn IncrementalStudy>,
) -> IndicatorOutput {
    let plot_count = descriptor.plots().len();
    let mut series: Vec<Vec<f64>> = descriptor
        .plots()
        .iter()
        .map(|_| Vec::with_capacity(bars.len()))
        .collect();
    let mut scratch = vec![f64::NAN; plot_count];
    for bar in bars {
        state.update(bar);
        state.write_values(&mut scratch);
        for (values, value) in series.iter_mut().zip(scratch.iter()) {
            values.push(*value);
        }
    }
    let plots = descriptor
        .plots()
        .iter()
        .zip(series)
        .map(|(spec, values)| PlotSeries::new(spec.id(), values))
        .collect();
    IndicatorOutput::new(plots)
}

/// Finds the highest of three finite values.
pub(crate) fn max3(first: f64, second: f64, third: f64) -> f64 {
    first.max(second).max(third)
}

/// Catalog of the built-in v1 studies keyed by indicator id.
pub struct BuiltinCatalog {
    definitions: BTreeMap<String, Box<dyn IndicatorDefinition>>,
}

impl std::fmt::Debug for BuiltinCatalog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BuiltinCatalog")
            .field("ids", &self.ids().collect::<Vec<_>>())
            .finish()
    }
}

impl BuiltinCatalog {
    /// Builds all built-in studies with validated descriptors.
    pub fn new() -> Result<Self, IndicatorError> {
        let studies: Vec<Box<dyn IndicatorDefinition>> = vec![
            Box::new(Sma::new()?),
            Box::new(Ema::new()?),
            Box::new(Vwap::new()?),
            Box::new(BollingerBands::new()?),
            Box::new(Rsi::new()?),
            Box::new(Macd::new()?),
            Box::new(Atr::new()?),
            Box::new(Stochastic::new()?),
            Box::new(Volume::new()?),
        ];
        let mut definitions = BTreeMap::new();
        for study in studies {
            definitions.insert(study.descriptor().id().to_owned(), study);
        }
        Ok(Self { definitions })
    }

    /// Looks up a built-in study by its descriptor id.
    pub fn get(&self, id: &str) -> Option<&dyn IndicatorDefinition> {
        self.definitions.get(id).map(|study| study.as_ref())
    }

    /// Iterates over built-in study ids in alphabetical order.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.definitions.keys().map(String::as_str)
    }

    /// Iterates over built-in study definitions in alphabetical id order.
    pub fn definitions(&self) -> impl Iterator<Item = &dyn IndicatorDefinition> {
        self.definitions.values().map(|study| study.as_ref())
    }

    /// Number of registered built-in studies.
    pub fn len(&self) -> usize {
        self.definitions.len()
    }

    /// Whether the catalog is empty (never true for a successfully built catalog).
    pub fn is_empty(&self) -> bool {
        self.definitions.is_empty()
    }

    /// Creates an incremental state for `id`, validating `settings` against the descriptor.
    pub fn create_state(
        &self,
        id: &str,
        settings: &StudySettings,
    ) -> Result<Box<dyn IncrementalStudy>, IndicatorError> {
        match id {
            Sma::ID => Ok(Box::new(Sma::new()?.state(settings)?)),
            Ema::ID => Ok(Box::new(Ema::new()?.state(settings)?)),
            Vwap::ID => Ok(Box::new(Vwap::new()?.state(settings)?)),
            BollingerBands::ID => Ok(Box::new(BollingerBands::new()?.state(settings)?)),
            Rsi::ID => Ok(Box::new(Rsi::new()?.state(settings)?)),
            Macd::ID => Ok(Box::new(Macd::new()?.state(settings)?)),
            Atr::ID => Ok(Box::new(Atr::new()?.state(settings)?)),
            Stochastic::ID => Ok(Box::new(Stochastic::new()?.state(settings)?)),
            Volume::ID => Ok(Box::new(Volume::new()?.state(settings)?)),
            _ => Err(IndicatorError::new(format!(
                "unknown built-in indicator '{id}'"
            ))),
        }
    }
}

/// Creates an incremental state for a built-in study id, validating settings.
///
/// Convenience wrapper over [`BuiltinCatalog::new`] + [`BuiltinCatalog::create_state`] for
/// callers that compute one study at a time.
pub fn create_incremental_study(
    indicator_id: &str,
    settings: &StudySettings,
) -> Result<Box<dyn IncrementalStudy>, IndicatorError> {
    BuiltinCatalog::new()?.create_state(indicator_id, settings)
}

/// Validates settings and returns the integer value of `id` converted to `usize`.
pub(crate) fn setting_usize(settings: &StudySettings, id: &str) -> Result<usize, IndicatorError> {
    let value = settings.get_int(id)?;
    usize::try_from(value)
        .map_err(|_| IndicatorError::new(format!("setting '{id}' must not be negative")))
}
