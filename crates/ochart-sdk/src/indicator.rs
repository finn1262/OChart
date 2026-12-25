//! Indicator extension contract: study descriptors, typed inputs, plots, settings and outputs.
//!
//! The contract is versioned by [`INDICATOR_CONTRACT_VERSION`]. Built-in study implementations
//! live in `ochart-indicators`; third-party studies compile against this contract. Computation is
//! pure: implementations must not perform IO, read clocks or mutate global state.

use std::collections::BTreeMap;
use std::fmt;

use ochart_core::ClosedBar;

/// Version of the `IndicatorDefinition` contract implemented by this crate.
///
/// Breaking changes to the contract increment this value and require compatibility notes.
pub const INDICATOR_CONTRACT_VERSION: u32 = 1;

const MAX_IDENTIFIER_LEN: usize = 64;

/// Error reported while validating an indicator descriptor, settings or output, or while
/// computing a study.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndicatorError {
    message: String,
}

impl IndicatorError {
    /// Creates an indicator error with a human-readable message.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// The human-readable error message.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for IndicatorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for IndicatorError {}

/// A typed study input value.
#[derive(Debug, Clone, PartialEq)]
pub enum InputValue {
    /// Floating-point input (always finite when validated against an [`InputSpec`]).
    Float(f64),
    /// Signed integer input (periods, lookbacks).
    Int(i64),
    /// Boolean toggle.
    Bool(bool),
    /// One of a fixed set of named choices.
    Choice(String),
}

impl InputValue {
    /// Human-readable type name used in validation errors.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Float(_) => "float",
            Self::Int(_) => "integer",
            Self::Bool(_) => "boolean",
            Self::Choice(_) => "choice",
        }
    }
}

/// Schema of a single study input: identifier, label, default, bounds and choices.
///
/// Numeric bounds and step apply to [`InputValue::Float`] and [`InputValue::Int`] inputs;
/// `choices` applies to [`InputValue::Choice`] inputs. The accepted value kind is fixed by the
/// default value's variant.
#[derive(Debug, Clone, PartialEq)]
pub struct InputSpec {
    id: String,
    label: String,
    default: InputValue,
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
    choices: Vec<String>,
}

impl InputSpec {
    fn base(id: &str, label: &str, default: InputValue) -> Result<Self, IndicatorError> {
        validate_identifier("input id", id)?;
        if label.trim().is_empty() {
            return Err(IndicatorError::new(format!(
                "input '{id}' label must not be empty"
            )));
        }
        if let InputValue::Float(value) = &default
            && !value.is_finite()
        {
            return Err(IndicatorError::new(format!(
                "input '{id}' default must be finite"
            )));
        }
        if let InputValue::Choice(choice) = &default
            && choice.is_empty()
        {
            return Err(IndicatorError::new(format!(
                "input '{id}' default choice must not be empty"
            )));
        }
        Ok(Self {
            id: id.to_owned(),
            label: label.to_owned(),
            default,
            min: None,
            max: None,
            step: None,
            choices: Vec::new(),
        })
    }

    fn set_numeric_bounds(
        &mut self,
        min: Option<f64>,
        max: Option<f64>,
        step: Option<f64>,
    ) -> Result<(), IndicatorError> {
        let id = &self.id;
        for (name, value) in [("min", min), ("max", max), ("step", step)] {
            if let Some(value) = value
                && !value.is_finite()
            {
                return Err(IndicatorError::new(format!(
                    "input '{id}' {name} must be finite"
                )));
            }
        }
        if let Some(step) = step
            && step <= 0.0
        {
            return Err(IndicatorError::new(format!(
                "input '{id}' step must be positive"
            )));
        }
        if let (Some(min), Some(max)) = (min, max)
            && min > max
        {
            return Err(IndicatorError::new(format!(
                "input '{id}' min must not exceed max"
            )));
        }
        self.min = min;
        self.max = max;
        self.step = step;
        Ok(())
    }

    /// Creates an input with no bounds from a default value.
    ///
    /// Prefer the typed constructors [`Self::float`], [`Self::integer`], [`Self::boolean`] and
    /// [`Self::choice`].
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        default: InputValue,
    ) -> Result<Self, IndicatorError> {
        Self::base(&id.into(), &label.into(), default)
    }

    /// Creates a floating-point input with optional inclusive bounds and step hint.
    pub fn float(
        id: impl Into<String>,
        label: impl Into<String>,
        default: f64,
        min: Option<f64>,
        max: Option<f64>,
        step: Option<f64>,
    ) -> Result<Self, IndicatorError> {
        let id = id.into();
        let mut spec = Self::base(&id, &label.into(), InputValue::Float(default))?;
        spec.set_numeric_bounds(min, max, step)?;
        if let Some(min) = min
            && default < min
        {
            return Err(IndicatorError::new(format!(
                "input '{id}' default is below min"
            )));
        }
        if let Some(max) = max
            && default > max
        {
            return Err(IndicatorError::new(format!(
                "input '{id}' default is above max"
            )));
        }
        Ok(spec)
    }

    /// Creates an integer input with optional inclusive bounds and step hint.
    pub fn integer(
        id: impl Into<String>,
        label: impl Into<String>,
        default: i64,
        min: Option<i64>,
        max: Option<i64>,
        step: Option<i64>,
    ) -> Result<Self, IndicatorError> {
        let id = id.into();
        if let Some(step) = step
            && step <= 0
        {
            return Err(IndicatorError::new(format!(
                "input '{id}' step must be positive"
            )));
        }
        if let (Some(min), Some(max)) = (min, max)
            && min > max
        {
            return Err(IndicatorError::new(format!(
                "input '{id}' min must not exceed max"
            )));
        }
        let mut spec = Self::base(&id, &label.into(), InputValue::Int(default))?;
        spec.set_numeric_bounds(
            min.map(|value| value as f64),
            max.map(|value| value as f64),
            step.map(|value| value as f64),
        )?;
        if let Some(min) = min
            && default < min
        {
            return Err(IndicatorError::new(format!(
                "input '{id}' default is below min"
            )));
        }
        if let Some(max) = max
            && default > max
        {
            return Err(IndicatorError::new(format!(
                "input '{id}' default is above max"
            )));
        }
        Ok(spec)
    }

    /// Creates a boolean toggle input.
    pub fn boolean(
        id: impl Into<String>,
        label: impl Into<String>,
        default: bool,
    ) -> Result<Self, IndicatorError> {
        Self::base(&id.into(), &label.into(), InputValue::Bool(default))
    }

    /// Creates a single-choice input from a non-empty list of unique, non-empty choices.
    pub fn choice(
        id: impl Into<String>,
        label: impl Into<String>,
        default: &str,
        choices: &[&str],
    ) -> Result<Self, IndicatorError> {
        let id = id.into();
        if choices.is_empty() {
            return Err(IndicatorError::new(format!(
                "input '{id}' must declare at least one choice"
            )));
        }
        let mut stored = Vec::with_capacity(choices.len());
        for choice in choices {
            if choice.is_empty() || choice.len() > MAX_IDENTIFIER_LEN {
                return Err(IndicatorError::new(format!(
                    "input '{id}' choice '{choice}' must be 1..={MAX_IDENTIFIER_LEN} bytes"
                )));
            }
            if choice.chars().any(char::is_whitespace) {
                return Err(IndicatorError::new(format!(
                    "input '{id}' choice '{choice}' must not contain whitespace"
                )));
            }
            if stored.iter().any(|existing| existing == choice) {
                return Err(IndicatorError::new(format!(
                    "input '{id}' has duplicate choice '{choice}'"
                )));
            }
            stored.push((*choice).to_owned());
        }
        if !stored.iter().any(|choice| choice == default) {
            return Err(IndicatorError::new(format!(
                "input '{id}' default choice '{default}' is not in the choice list"
            )));
        }
        let mut spec = Self::base(&id, &label.into(), InputValue::Choice(default.to_owned()))?;
        spec.choices = stored;
        Ok(spec)
    }

    /// Identifier used as the key in [`StudySettings`].
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Human-readable label for the settings editor.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Default value used by [`StudySettings::from_defaults`].
    pub fn default_value(&self) -> &InputValue {
        &self.default
    }

    /// Optional inclusive numeric lower bound.
    pub const fn min(&self) -> Option<f64> {
        self.min
    }

    /// Optional inclusive numeric upper bound.
    pub const fn max(&self) -> Option<f64> {
        self.max
    }

    /// Optional numeric step hint for editors.
    pub const fn step(&self) -> Option<f64> {
        self.step
    }

    /// Allowed choices for [`InputValue::Choice`] inputs; empty for other kinds.
    pub fn choices(&self) -> &[String] {
        &self.choices
    }

    /// Validates one value against this input's kind, bounds and choices.
    pub fn validate_value(&self, value: &InputValue) -> Result<(), IndicatorError> {
        let id = &self.id;
        match (&self.default, value) {
            (InputValue::Float(_), InputValue::Float(actual)) => {
                if !actual.is_finite() {
                    return Err(IndicatorError::new(format!(
                        "input '{id}' value must be finite"
                    )));
                }
                if let Some(min) = self.min
                    && *actual < min
                {
                    return Err(IndicatorError::new(format!(
                        "input '{id}' value {actual} is below min {min}"
                    )));
                }
                if let Some(max) = self.max
                    && *actual > max
                {
                    return Err(IndicatorError::new(format!(
                        "input '{id}' value {actual} is above max {max}"
                    )));
                }
                Ok(())
            }
            (InputValue::Int(_), InputValue::Int(actual)) => {
                let as_float = *actual as f64;
                if let Some(min) = self.min
                    && as_float < min
                {
                    return Err(IndicatorError::new(format!(
                        "input '{id}' value {actual} is below min {}",
                        min as i64
                    )));
                }
                if let Some(max) = self.max
                    && as_float > max
                {
                    return Err(IndicatorError::new(format!(
                        "input '{id}' value {actual} is above max {}",
                        max as i64
                    )));
                }
                Ok(())
            }
            (InputValue::Bool(_), InputValue::Bool(_)) => Ok(()),
            (InputValue::Choice(_), InputValue::Choice(actual)) => {
                if self.choices.iter().any(|choice| choice == actual) {
                    Ok(())
                } else {
                    Err(IndicatorError::new(format!(
                        "input '{id}' choice '{actual}' is not allowed"
                    )))
                }
            }
            (default, _) => Err(IndicatorError::new(format!(
                "input '{id}' expects a {} value, got {}",
                default.type_name(),
                value.type_name()
            ))),
        }
    }
}

/// Where a study plot is drawn relative to the price pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlotPlacement {
    /// Drawn over the price series in the main pane.
    Overlay,
    /// Drawn in the study's own pane (or paired pane).
    OwnPane,
}

/// Visual representation of one study plot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlotKind {
    /// Continuous line through the plot values.
    Line,
    /// Vertical histogram bars from the pane baseline.
    Histogram,
    /// Line with a filled area beneath it.
    Area,
    /// Discrete point markers.
    Dots,
}

/// Static description of one study plot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlotSpec {
    id: String,
    label: String,
    placement: PlotPlacement,
    kind: PlotKind,
    default_color: [u8; 4],
}

impl PlotSpec {
    /// Creates a validated plot description.
    ///
    /// `id` must be a lowercase identifier and `label` must not be blank.
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        placement: PlotPlacement,
        kind: PlotKind,
        default_color: [u8; 4],
    ) -> Result<Self, IndicatorError> {
        let id = id.into();
        validate_identifier("plot id", &id)?;
        let label = label.into();
        if label.trim().is_empty() {
            return Err(IndicatorError::new(format!(
                "plot '{id}' label must not be empty"
            )));
        }
        Ok(Self {
            id,
            label,
            placement,
            kind,
            default_color,
        })
    }

    /// Identifier used to match [`PlotSeries::plot_id`] and settings/persistence records.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Human-readable label for the legend.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Pane placement of the plot.
    pub const fn placement(&self) -> PlotPlacement {
        self.placement
    }

    /// Visual kind of the plot.
    pub const fn kind(&self) -> PlotKind {
        self.kind
    }

    /// Default RGBA color of the plot.
    pub const fn default_color(&self) -> [u8; 4] {
        self.default_color
    }
}

/// Static description of a study: identity, inputs and plots.
#[derive(Debug, Clone, PartialEq)]
pub struct IndicatorDescriptor {
    id: String,
    name: String,
    description: String,
    inputs: Vec<InputSpec>,
    plots: Vec<PlotSpec>,
    contract_version: u32,
}

impl IndicatorDescriptor {
    /// Creates a validated descriptor using the current contract version.
    ///
    /// `id` must be a lowercase identifier; `name` and `description` must not be blank; input
    /// ids and plot ids must each be unique and at least one plot is required.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        description: impl Into<String>,
        inputs: Vec<InputSpec>,
        plots: Vec<PlotSpec>,
    ) -> Result<Self, IndicatorError> {
        let id = id.into();
        validate_identifier("indicator id", &id)?;
        let name = name.into();
        if name.trim().is_empty() {
            return Err(IndicatorError::new("indicator name must not be empty"));
        }
        let description = description.into();
        if description.trim().is_empty() {
            return Err(IndicatorError::new(
                "indicator description must not be empty",
            ));
        }
        for (index, input) in inputs.iter().enumerate() {
            if inputs[..index]
                .iter()
                .any(|existing| existing.id() == input.id())
            {
                return Err(IndicatorError::new(format!(
                    "duplicate input id '{}' in indicator '{id}'",
                    input.id()
                )));
            }
        }
        if plots.is_empty() {
            return Err(IndicatorError::new(format!(
                "indicator '{id}' must declare at least one plot"
            )));
        }
        for (index, plot) in plots.iter().enumerate() {
            if plots[..index]
                .iter()
                .any(|existing| existing.id() == plot.id())
            {
                return Err(IndicatorError::new(format!(
                    "duplicate plot id '{}' in indicator '{id}'",
                    plot.id()
                )));
            }
        }
        Ok(Self {
            id,
            name,
            description,
            inputs,
            plots,
            contract_version: INDICATOR_CONTRACT_VERSION,
        })
    }

    /// Stable lowercase identifier of the study, for example `"sma"`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Human-readable study name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Human-readable study description.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// Input schema in display order.
    pub fn inputs(&self) -> &[InputSpec] {
        &self.inputs
    }

    /// Plot schema in output order.
    pub fn plots(&self) -> &[PlotSpec] {
        &self.plots
    }

    /// Contract version this descriptor was built against.
    pub const fn contract_version(&self) -> u32 {
        self.contract_version
    }

    /// Finds an input schema by id.
    pub fn input(&self, id: &str) -> Option<&InputSpec> {
        self.inputs.iter().find(|input| input.id() == id)
    }

    /// Finds a plot schema by id.
    pub fn plot(&self, id: &str) -> Option<&PlotSpec> {
        self.plots.iter().find(|plot| plot.id() == id)
    }
}

/// Values for every input of a study, keyed by [`InputSpec::id`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StudySettings {
    values: BTreeMap<String, InputValue>,
}

impl StudySettings {
    /// Creates empty settings; use [`Self::from_defaults`] for a complete study configuration.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates settings populated from every input default of `descriptor`.
    pub fn from_defaults(descriptor: &IndicatorDescriptor) -> Self {
        let mut values = BTreeMap::new();
        for input in descriptor.inputs() {
            values.insert(input.id().to_owned(), input.default_value().clone());
        }
        Self { values }
    }

    /// Returns the stored value for `id`, if present.
    pub fn get(&self, id: &str) -> Option<&InputValue> {
        self.values.get(id)
    }

    /// Adds or replaces a value, returning the updated settings (builder style).
    pub fn with_value(mut self, id: impl Into<String>, value: InputValue) -> Self {
        self.values.insert(id.into(), value);
        self
    }

    /// Iterates over stored values in key order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &InputValue)> {
        self.values.iter().map(|(key, value)| (key.as_str(), value))
    }

    /// Number of stored values.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// Whether no values are stored.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Reads a floating-point setting, failing on missing, wrong-kind or non-finite values.
    pub fn get_f64(&self, id: &str) -> Result<f64, IndicatorError> {
        match self.values.get(id) {
            Some(InputValue::Float(value)) if value.is_finite() => Ok(*value),
            Some(InputValue::Float(_)) => Err(IndicatorError::new(format!(
                "setting '{id}' must be finite"
            ))),
            Some(other) => Err(IndicatorError::new(format!(
                "setting '{id}' must be float, got {}",
                other.type_name()
            ))),
            None => Err(IndicatorError::new(format!("missing setting '{id}'"))),
        }
    }

    /// Reads a signed integer setting.
    pub fn get_int(&self, id: &str) -> Result<i64, IndicatorError> {
        match self.values.get(id) {
            Some(InputValue::Int(value)) => Ok(*value),
            Some(other) => Err(IndicatorError::new(format!(
                "setting '{id}' must be integer, got {}",
                other.type_name()
            ))),
            None => Err(IndicatorError::new(format!("missing setting '{id}'"))),
        }
    }

    /// Reads a boolean setting.
    pub fn get_bool(&self, id: &str) -> Result<bool, IndicatorError> {
        match self.values.get(id) {
            Some(InputValue::Bool(value)) => Ok(*value),
            Some(other) => Err(IndicatorError::new(format!(
                "setting '{id}' must be boolean, got {}",
                other.type_name()
            ))),
            None => Err(IndicatorError::new(format!("missing setting '{id}'"))),
        }
    }

    /// Reads a choice setting.
    pub fn get_choice(&self, id: &str) -> Result<&str, IndicatorError> {
        match self.values.get(id) {
            Some(InputValue::Choice(value)) => Ok(value.as_str()),
            Some(other) => Err(IndicatorError::new(format!(
                "setting '{id}' must be choice, got {}",
                other.type_name()
            ))),
            None => Err(IndicatorError::new(format!("missing setting '{id}'"))),
        }
    }

    /// Validates these settings against a descriptor: every declared input must be present with a
    /// value of the right kind inside its bounds or choices, and no unknown keys may exist.
    pub fn validate(&self, descriptor: &IndicatorDescriptor) -> Result<(), IndicatorError> {
        for input in descriptor.inputs() {
            let Some(value) = self.values.get(input.id()) else {
                return Err(IndicatorError::new(format!(
                    "missing setting '{}' for indicator '{}'",
                    input.id(),
                    descriptor.id()
                )));
            };
            input.validate_value(value)?;
        }
        for key in self.values.keys() {
            if descriptor.input(key).is_none() {
                return Err(IndicatorError::new(format!(
                    "unknown setting '{key}' for indicator '{}'",
                    descriptor.id()
                )));
            }
        }
        Ok(())
    }
}

/// One plot's computed values: one value per input bar, in bar order.
///
/// Warmup positions are [`f64::NAN`]; after the first finite value every value must be finite.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotSeries {
    plot_id: String,
    values: Vec<f64>,
}

impl PlotSeries {
    /// Creates a plot series for `plot_id` from its per-bar values.
    pub fn new(plot_id: impl Into<String>, values: Vec<f64>) -> Self {
        Self {
            plot_id: plot_id.into(),
            values,
        }
    }

    /// Identifier matching a [`PlotSpec::id`] of the study descriptor.
    pub fn plot_id(&self) -> &str {
        &self.plot_id
    }

    /// Computed values aligned with the input bars.
    pub fn values(&self) -> &[f64] {
        &self.values
    }
}

/// Result of a study computation: one [`PlotSeries`] per descriptor plot, in descriptor order.
#[derive(Debug, Clone, PartialEq)]
pub struct IndicatorOutput {
    plots: Vec<PlotSeries>,
}

impl IndicatorOutput {
    /// Creates an output from plot series in descriptor plot order.
    pub fn new(plots: Vec<PlotSeries>) -> Self {
        Self { plots }
    }

    /// All plot series in descriptor plot order.
    pub fn plots(&self) -> &[PlotSeries] {
        &self.plots
    }

    /// Finds a plot series by plot id.
    pub fn plot(&self, plot_id: &str) -> Option<&PlotSeries> {
        self.plots.iter().find(|plot| plot.plot_id() == plot_id)
    }

    /// Validates the output against its descriptor and the number of input bars.
    ///
    /// Plot ids must match the descriptor plot order, every vector must have exactly
    /// `bar_count` values, values must not be infinite, and NaN may only appear as a warmup
    /// prefix (no NaN after the first finite value).
    pub fn validate(
        &self,
        descriptor: &IndicatorDescriptor,
        bar_count: usize,
    ) -> Result<(), IndicatorError> {
        if self.plots.len() != descriptor.plots().len() {
            return Err(IndicatorError::new(format!(
                "indicator '{}' expected {} plots, got {}",
                descriptor.id(),
                descriptor.plots().len(),
                self.plots.len()
            )));
        }
        for (expected, actual) in descriptor.plots().iter().zip(self.plots.iter()) {
            if actual.plot_id() != expected.id() {
                return Err(IndicatorError::new(format!(
                    "indicator '{}' plot '{}' is in the wrong position (found '{}')",
                    descriptor.id(),
                    expected.id(),
                    actual.plot_id()
                )));
            }
            if actual.values().len() != bar_count {
                return Err(IndicatorError::new(format!(
                    "indicator '{}' plot '{}' has {} values for {bar_count} bars",
                    descriptor.id(),
                    expected.id(),
                    actual.values().len()
                )));
            }
            let mut seen_finite = false;
            for (index, value) in actual.values().iter().enumerate() {
                if value.is_infinite() {
                    return Err(IndicatorError::new(format!(
                        "indicator '{}' plot '{}' has an infinite value at index {index}",
                        descriptor.id(),
                        expected.id()
                    )));
                }
                if value.is_nan() {
                    if seen_finite {
                        return Err(IndicatorError::new(format!(
                            "indicator '{}' plot '{}' has a NaN after a finite value at index {index}",
                            descriptor.id(),
                            expected.id()
                        )));
                    }
                } else {
                    seen_finite = true;
                }
            }
        }
        Ok(())
    }
}

/// Contract implemented by every study (built-in or third-party).
///
/// A study owns its static descriptor and computes all plots for a contiguous slice of closed
/// bars. Implementations must be deterministic, pure (no globals, clocks, IO or network) and
/// must respect the no-lookahead rule: each output value at index `t` may depend only on bars
/// `0..=t`.
///
/// # Compatibility
///
/// This is contract version `INDICATOR_CONTRACT_VERSION` (currently 1). Removing or changing an
/// existing method or type increments the version and requires a compatibility note and ADR.
/// Adding a defaulted method is non-breaking.
///
/// # Examples
///
/// ```
/// use ochart_core::ClosedBar;
/// use ochart_sdk::{
///     IndicatorDefinition, IndicatorDescriptor, IndicatorError, IndicatorOutput, InputSpec,
///     PlotKind, PlotPlacement, PlotSpec, PlotSeries, StudySettings,
/// };
///
/// struct CloseLine {
///     descriptor: IndicatorDescriptor,
/// }
///
/// impl CloseLine {
///     fn new() -> Result<Self, IndicatorError> {
///         let descriptor = IndicatorDescriptor::new(
///             "close-line",
///             "Close line",
///             "Plots each bar close.",
///             vec![InputSpec::integer("offset", "Offset", 0, Some(-10), Some(10), Some(1))?],
///             vec![PlotSpec::new(
///                 "close",
///                 "Close",
///                 PlotPlacement::Overlay,
///                 PlotKind::Line,
///                 [33, 150, 243, 255],
///             )?],
///         )?;
///         Ok(Self { descriptor })
///     }
/// }
///
/// impl IndicatorDefinition for CloseLine {
///     fn descriptor(&self) -> &IndicatorDescriptor {
///         &self.descriptor
///     }
///
///     fn compute(
///         &self,
///         bars: &[ClosedBar],
///         settings: &StudySettings,
///     ) -> Result<IndicatorOutput, IndicatorError> {
///         settings.validate(&self.descriptor)?;
///         let offset = settings.get_int("offset")?;
///         let values = bars
///             .iter()
///             .enumerate()
///             .map(|(index, bar)| {
///                 let source = index as i64 + offset;
///                 if source < 0 {
///                     f64::NAN
///                 } else {
///                     bars[source as usize].close()
///                 }
///             })
///             .collect();
///         let output = IndicatorOutput::new(vec![PlotSeries::new("close", values)]);
///         output.validate(&self.descriptor, bars.len())?;
///         Ok(output)
///     }
/// }
///
/// fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let study = CloseLine::new()?;
///     let settings = StudySettings::from_defaults(study.descriptor());
///     let bars = [ClosedBar::new(0, 10.0, 12.0, 9.0, 11.0, 5.0)?];
///     let output = study.compute(&bars, &settings)?;
///     assert_eq!(output.plot("close").map(|plot| plot.values()[0]), Some(11.0));
///     Ok(())
/// }
/// ```
pub trait IndicatorDefinition: Send + Sync {
    /// Returns the static descriptor of this study.
    fn descriptor(&self) -> &IndicatorDescriptor;

    /// Computes all plots for `bars` under `settings`.
    ///
    /// Implementations validate `settings` against their descriptor and return an error rather
    /// than panicking on invalid or missing inputs. The returned output has one value per bar for
    /// each descriptor plot; warmup positions are `NaN`.
    fn compute(
        &self,
        bars: &[ClosedBar],
        settings: &StudySettings,
    ) -> Result<IndicatorOutput, IndicatorError>;
}

fn validate_identifier(kind: &str, value: &str) -> Result<(), IndicatorError> {
    if value.is_empty() || value.len() > MAX_IDENTIFIER_LEN {
        return Err(IndicatorError::new(format!(
            "{kind} '{value}' must be 1..={MAX_IDENTIFIER_LEN} bytes"
        )));
    }
    let mut bytes = value.bytes();
    let first = bytes.next().unwrap_or_default();
    if !first.is_ascii_lowercase() {
        return Err(IndicatorError::new(format!(
            "{kind} '{value}' must start with a lowercase ASCII letter"
        )));
    }
    if !value.bytes().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-'
    }) {
        return Err(IndicatorError::new(format!(
            "{kind} '{value}' may contain only lowercase ASCII letters, digits, '_' and '-'"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_descriptor() -> IndicatorDescriptor {
        IndicatorDescriptor::new(
            "demo",
            "Demo",
            "Descriptor used by contract tests.",
            vec![
                InputSpec::integer("period", "Period", 14, Some(1), Some(200), Some(1))
                    .expect("integer input"),
                InputSpec::float("scale", "Scale", 2.0, Some(0.1), Some(10.0), Some(0.1))
                    .expect("float input"),
                InputSpec::boolean("show", "Show", true).expect("boolean input"),
                InputSpec::choice("mode", "Mode", "fast", &["fast", "slow"]).expect("choice input"),
            ],
            vec![
                PlotSpec::new(
                    "line",
                    "Line",
                    PlotPlacement::Overlay,
                    PlotKind::Line,
                    [1, 2, 3, 255],
                )
                .expect("plot"),
                PlotSpec::new(
                    "hist",
                    "Histogram",
                    PlotPlacement::OwnPane,
                    PlotKind::Histogram,
                    [4, 5, 6, 255],
                )
                .expect("plot"),
            ],
        )
        .expect("descriptor")
    }

    #[test]
    fn descriptor_exposes_schema_and_contract_version() {
        let descriptor = sample_descriptor();
        assert_eq!(descriptor.id(), "demo");
        assert_eq!(descriptor.name(), "Demo");
        assert_eq!(descriptor.plots().len(), 2);
        assert_eq!(descriptor.inputs().len(), 4);
        assert_eq!(descriptor.contract_version(), INDICATOR_CONTRACT_VERSION);
        assert_eq!(
            descriptor.input("period").and_then(|input| input.max()),
            Some(200.0)
        );
        assert_eq!(
            descriptor.plot("hist").map(|plot| plot.kind()),
            Some(PlotKind::Histogram)
        );
        assert!(descriptor.input("missing").is_none());
    }

    #[test]
    fn descriptor_rejects_invalid_ids_duplicates_and_empty_plots() {
        let plot = || {
            PlotSpec::new(
                "line",
                "Line",
                PlotPlacement::Overlay,
                PlotKind::Line,
                [0; 4],
            )
            .expect("valid plot")
        };
        assert!(IndicatorDescriptor::new("Bad", "X", "d", vec![], vec![plot()]).is_err());
        assert!(IndicatorDescriptor::new("ok", " ", "d", vec![], vec![plot()]).is_err());
        assert!(IndicatorDescriptor::new("ok", "X", " ", vec![], vec![plot()]).is_err());
        assert!(IndicatorDescriptor::new("ok", "X", "d", vec![], vec![]).is_err());
        assert!(IndicatorDescriptor::new("ok", "X", "d", vec![], vec![plot(), plot()]).is_err());
        let input = || {
            InputSpec::integer("period", "Period", 1, Some(1), Some(10), Some(1))
                .expect("valid input")
        };
        assert!(
            IndicatorDescriptor::new("ok", "X", "d", vec![input(), input()], vec![plot()]).is_err()
        );
    }

    #[test]
    fn input_specs_validate_kind_bounds_and_choices() {
        let int = InputSpec::integer("period", "Period", 14, Some(2), Some(20), Some(1))
            .expect("valid integer");
        assert!(int.validate_value(&InputValue::Int(2)).is_ok());
        assert!(int.validate_value(&InputValue::Int(21)).is_err());
        assert!(int.validate_value(&InputValue::Int(1)).is_err());
        assert!(int.validate_value(&InputValue::Float(10.0)).is_err());

        let float = InputSpec::float("k", "Multiplier", 2.0, Some(0.5), Some(5.0), Some(0.1))
            .expect("valid float");
        assert!(float.validate_value(&InputValue::Float(2.5)).is_ok());
        assert!(float.validate_value(&InputValue::Float(f64::NAN)).is_err());
        assert!(float.validate_value(&InputValue::Float(9.0)).is_err());

        let choice = InputSpec::choice("mode", "Mode", "a", &["a", "b"]).expect("valid choice");
        assert!(
            choice
                .validate_value(&InputValue::Choice("b".to_owned()))
                .is_ok()
        );
        assert!(
            choice
                .validate_value(&InputValue::Choice("c".to_owned()))
                .is_err()
        );

        assert!(InputSpec::integer("p", "P", 1, Some(5), Some(2), None).is_err());
        assert!(InputSpec::integer("p", "P", 1, None, None, Some(0)).is_err());
        assert!(InputSpec::integer("p", "P", 9, Some(1), Some(5), None).is_err());
        assert!(InputSpec::float("p", "P", f64::INFINITY, None, None, None).is_err());
        assert!(InputSpec::float("p", "P", 1.0, None, None, Some(0.0)).is_err());
        assert!(InputSpec::choice("m", "M", "z", &["a", "b"]).is_err());
        assert!(InputSpec::choice("m", "M", "a", &["a", "a"]).is_err());
        assert!(InputSpec::choice("m", "M", "a", &[]).is_err());
        assert!(InputSpec::boolean("", "Flag", true).is_err());
    }

    #[test]
    fn settings_defaults_overrides_and_validation() {
        let descriptor = sample_descriptor();
        let defaults = StudySettings::from_defaults(&descriptor);
        assert_eq!(defaults.len(), 4);
        assert_eq!(defaults.get_int("period").expect("int"), 14);
        assert_eq!(defaults.get_f64("scale").expect("float"), 2.0);
        assert!(defaults.get_bool("show").expect("bool"));
        assert_eq!(defaults.get_choice("mode").expect("choice"), "fast");
        defaults.validate(&descriptor).expect("defaults are valid");

        let custom = defaults
            .clone()
            .with_value("period", InputValue::Int(20))
            .with_value("mode", InputValue::Choice("slow".to_owned()));
        custom.validate(&descriptor).expect("custom is valid");
        assert_eq!(custom.get_int("period").expect("int"), 20);
        assert_eq!(custom.iter().count(), 4);

        let out_of_range = custom.clone().with_value("period", InputValue::Int(500));
        assert!(out_of_range.validate(&descriptor).is_err());
        let wrong_type = custom.clone().with_value("show", InputValue::Int(1));
        assert!(wrong_type.validate(&descriptor).is_err());
        assert!(wrong_type.get_bool("show").is_err());
        let unknown = custom.clone().with_value("extra", InputValue::Bool(true));
        assert!(unknown.validate(&descriptor).is_err());
        let mut missing = custom.clone();
        missing.values.remove("show");
        assert!(missing.validate(&descriptor).is_err());
        assert!(missing.get_f64("show").is_err());
        assert!(custom.get_choice("period").is_err());
        assert!(custom.get_int("nope").is_err());
        assert!(StudySettings::new().is_empty());
    }

    #[test]
    fn output_validation_enforces_plots_lengths_and_values() {
        let descriptor = sample_descriptor();
        let valid = IndicatorOutput::new(vec![
            PlotSeries::new("line", vec![f64::NAN, 1.0, 2.0]),
            PlotSeries::new("hist", vec![0.0, 1.0, -1.0]),
        ]);
        valid.validate(&descriptor, 3).expect("valid output");

        let short = IndicatorOutput::new(vec![
            PlotSeries::new("line", vec![1.0]),
            PlotSeries::new("hist", vec![0.0]),
        ]);
        assert!(short.validate(&descriptor, 2).is_err());

        let wrong_order = IndicatorOutput::new(vec![
            PlotSeries::new("hist", vec![0.0, 0.0]),
            PlotSeries::new("line", vec![1.0, 1.0]),
        ]);
        assert!(wrong_order.validate(&descriptor, 2).is_err());

        let missing = IndicatorOutput::new(vec![PlotSeries::new("line", vec![1.0, 1.0])]);
        assert!(missing.validate(&descriptor, 2).is_err());

        let hole = IndicatorOutput::new(vec![
            PlotSeries::new("line", vec![1.0, f64::NAN]),
            PlotSeries::new("hist", vec![0.0, 0.0]),
        ]);
        assert!(hole.validate(&descriptor, 2).is_err());

        let infinite = IndicatorOutput::new(vec![
            PlotSeries::new("line", vec![f64::INFINITY]),
            PlotSeries::new("hist", vec![0.0]),
        ]);
        assert!(infinite.validate(&descriptor, 1).is_err());
    }
}
