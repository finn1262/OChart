//! Studies (indicators) on chart panes: descriptor-driven study instances, settings
//! validation and editor drafts, background computation through `ochart_indicators` (incremental
//! runtime or optional compute swarm), swarm diagnostics/comparison, engine plot rebuilding and
//! crosshair-aware legend lines.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use ochart_core::{ClosedBar, FormingBar, SeriesKey};
use ochart_engine::{
    Chart as EngineChart, PlotKind as EnginePlotKind, PlotPlacement as EnginePlotPlacement,
    StudyPlot,
};
use ochart_indicators::{
    AgentLogEntry, BuiltinCatalog, CancelToken, ComputeSwarm, IndicatorRuntime,
    REVIEW_RELATIVE_TOLERANCE, RuntimeConfig, StudyRequest, StudyTask, SwarmConfig, WorkItem,
    create_incremental_study, plots_agree,
};
use ochart_render::{Color, DisplayList, Rect, TextStyle};
use ochart_sdk::{
    IndicatorDescriptor, InputSpec, InputValue, PlotKind as SdkPlotKind,
    PlotPlacement as SdkPlotPlacement, PlotSeries, StudySettings,
};
use ochart_storage::SettingValue;

use crate::probe::{WorkHook, WorkKind};
use crate::state::{MAX_PANES, PaneRuntime};

/// Lifecycle of one study instance on a pane.
#[derive(Clone, Debug, PartialEq)]
pub enum StudyStatus {
    /// Waiting for the background worker (values are never shown while loading).
    Loading,
    /// Computed for the pane's current series revision.
    Ready,
    /// Computation or validation failed with a plain-language message.
    Error(String),
}

impl StudyStatus {
    /// Short human label used by the studies panel and diagnostics.
    pub fn label(&self) -> String {
        match self {
            Self::Loading => String::from("calculating..."),
            Self::Ready => String::from("ready"),
            Self::Error(message) => format!("error: {message}"),
        }
    }
}

/// One configured study on a pane.
#[derive(Clone, Debug, PartialEq)]
pub struct StudyInstance {
    /// Unique identifier within the pane (also the engine study id).
    pub id: String,
    /// Built-in indicator descriptor id such as `sma`.
    pub indicator_id: String,
    /// Descriptor display name captured when the study was added.
    pub name: String,
    /// Whether plots are drawn.
    pub visible: bool,
    /// Validated input settings.
    pub settings: StudySettings,
    /// Current compute state.
    pub status: StudyStatus,
    /// Plot series for the current series revision (empty until ready).
    pub plots: Vec<PlotSeries>,
    /// Series revision the plots were computed for.
    pub revision: u64,
}

impl StudyInstance {
    /// Creates a loading instance without computed values.
    pub fn loading(
        id: String,
        indicator_id: String,
        name: String,
        settings: StudySettings,
    ) -> Self {
        Self {
            id,
            indicator_id,
            name,
            visible: true,
            settings,
            status: StudyStatus::Loading,
            plots: Vec::new(),
            revision: 0,
        }
    }

    /// Clears computed values and marks the study as calculating (never keeps stale plots).
    pub fn mark_calculating(&mut self) {
        self.status = StudyStatus::Loading;
        self.plots.clear();
        self.revision = 0;
    }

    /// Values of a plot in descriptor order, when the study is ready.
    pub fn plot_values(&self, plot_id: &str) -> Option<&[f64]> {
        if self.status != StudyStatus::Ready {
            return None;
        }
        self.plots
            .iter()
            .find(|series| series.plot_id() == plot_id)
            .map(PlotSeries::values)
    }
}

/// Undo snapshot of one study configuration (never contains computed values).
#[derive(Clone, Debug, PartialEq)]
pub struct StudySnapshot {
    /// Instance id within the pane.
    pub id: String,
    /// Built-in indicator descriptor id.
    pub indicator_id: String,
    /// Descriptor display name.
    pub name: String,
    /// Whether plots are drawn.
    pub visible: bool,
    /// Configured input settings.
    pub settings: StudySettings,
}

/// Captures the undo snapshot of a pane's studies.
pub fn snapshot_studies(studies: &[StudyInstance]) -> Vec<StudySnapshot> {
    studies
        .iter()
        .map(|study| StudySnapshot {
            id: study.id.clone(),
            indicator_id: study.indicator_id.clone(),
            name: study.name.clone(),
            visible: study.visible,
            settings: study.settings.clone(),
        })
        .collect()
}

/// Rebuilds loading study instances from undo snapshots.
pub fn restore_studies(snapshots: &[StudySnapshot]) -> Vec<StudyInstance> {
    snapshots
        .iter()
        .map(|snapshot| {
            StudyInstance::loading(
                snapshot.id.clone(),
                snapshot.indicator_id.clone(),
                snapshot.name.clone(),
                snapshot.settings.clone(),
            )
        })
        .collect()
}

/// Converts a descriptor name into a storage-safe, unique instance id.
///
/// The id is ASCII alphanumeric (with dots allowed for duplicate suffixes) and at most 64 bytes;
/// duplicates receive `.2`, `.3`, ... suffixes.
pub fn unique_study_id(existing: &[StudyInstance], name: &str) -> String {
    let mut base: String = name
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .take(48)
        .collect();
    if base.is_empty() || !base.as_bytes()[0].is_ascii_alphanumeric() {
        base.insert(0, 'S');
    }
    let mut candidate = base.clone();
    let mut suffix = 1u32;
    while existing.iter().any(|study| study.id == candidate) {
        suffix += 1;
        candidate = format!("{base}.{suffix}");
    }
    candidate
}

/// Adds a built-in study with default settings to a pane's study list (marked as calculating).
pub fn add_study(
    catalog: &BuiltinCatalog,
    studies: &mut Vec<StudyInstance>,
    indicator_id: &str,
) -> Result<String, String> {
    let definition = catalog
        .get(indicator_id)
        .ok_or_else(|| format!("unknown study '{indicator_id}'"))?;
    let descriptor = definition.descriptor();
    let settings = StudySettings::from_defaults(descriptor);
    let id = unique_study_id(studies, descriptor.name());
    studies.push(StudyInstance::loading(
        id.clone(),
        indicator_id.to_owned(),
        descriptor.name().to_owned(),
        settings,
    ));
    Ok(id)
}

/// Converts SDK plot placement to the engine enum.
pub fn engine_placement(placement: SdkPlotPlacement) -> EnginePlotPlacement {
    match placement {
        SdkPlotPlacement::Overlay => EnginePlotPlacement::Overlay,
        SdkPlotPlacement::OwnPane => EnginePlotPlacement::OwnPane,
    }
}

/// Converts SDK plot kind to the engine enum.
pub fn engine_kind(kind: SdkPlotKind) -> EnginePlotKind {
    match kind {
        SdkPlotKind::Line => EnginePlotKind::Line,
        SdkPlotKind::Histogram => EnginePlotKind::Histogram,
        SdkPlotKind::Area => EnginePlotKind::Area,
        SdkPlotKind::Dots => EnginePlotKind::Dots,
    }
}

/// Converts a descriptor RGBA tuple to a render color.
pub fn color_from_rgba(rgba: [u8; 4]) -> Color {
    Color::rgba(rgba[0], rgba[1], rgba[2], rgba[3])
}

/// Rebuilds the engine study plots of the pane's chart from the app's study instances.
///
/// Studies that are loading, failed or hidden contribute no values, so the chart never displays
/// stale or partial results.
pub fn rebuild_chart_study_plots(
    chart: &mut EngineChart,
    studies: &[StudyInstance],
    catalog: &BuiltinCatalog,
) {
    let Some(pane) = chart.panes.first_mut() else {
        return;
    };
    pane.studies.clear();
    for instance in studies {
        let Some(descriptor) = catalog
            .get(&instance.indicator_id)
            .map(|def| def.descriptor())
        else {
            continue;
        };
        if instance.status != StudyStatus::Ready || instance.revision == 0 {
            continue;
        }
        for spec in descriptor.plots() {
            let Some(series) = instance
                .plots
                .iter()
                .find(|series| series.plot_id() == spec.id())
            else {
                continue;
            };
            let plot = StudyPlot::new(
                instance.id.clone(),
                spec.id().to_owned(),
                spec.label().to_owned(),
                engine_placement(spec.placement()),
                engine_kind(spec.kind()),
                color_from_rgba(spec.default_color()),
                series.values().to_vec(),
            )
            .with_visible(instance.visible);
            pane.studies.push(plot);
        }
    }
}

/// True when the pane's chart currently contains no study plot values.
pub fn chart_has_no_study_plots(chart: &EngineChart) -> bool {
    chart
        .panes
        .first()
        .is_none_or(|pane| pane.studies.is_empty())
}

/// Validates settings against the descriptor and the study's semantic state constructor.
///
/// Catches both schema violations (missing/unknown keys, wrong type, out-of-range values,
/// invalid choices) and indicator-specific constraints enforced by the incremental state
/// (for example MACD `fast_period < slow_period`).
pub fn validate_study_settings(
    catalog: &BuiltinCatalog,
    indicator_id: &str,
    settings: &StudySettings,
) -> Result<IndicatorDescriptor, String> {
    let definition = catalog
        .get(indicator_id)
        .ok_or_else(|| format!("unknown study '{indicator_id}'"))?;
    let descriptor = definition.descriptor();
    settings
        .validate(descriptor)
        .map_err(|error| error.to_string())?;
    create_incremental_study(indicator_id, settings).map_err(|error| error.to_string())?;
    Ok(descriptor.clone())
}

/// Converts typed study settings into the workspace storage map.
pub fn settings_to_storage(settings: &StudySettings) -> BTreeMap<String, SettingValue> {
    let mut map = BTreeMap::new();
    for (key, value) in settings.iter() {
        let stored = match value {
            InputValue::Bool(flag) => SettingValue::Bool(*flag),
            InputValue::Int(number) => SettingValue::Int(*number),
            InputValue::Float(number) => {
                // Round to six decimals so stored JSON floats stay checksum-stable.
                let rounded = if number.is_finite() {
                    let rounded = (number * 1_000_000.0).round() / 1_000_000.0;
                    if rounded == 0.0 { 0.0 } else { rounded }
                } else {
                    0.0
                };
                SettingValue::Float(rounded)
            }
            InputValue::Choice(choice) => SettingValue::Text(choice.clone()),
        };
        map.insert(key.to_owned(), stored);
    }
    map
}

/// Converts a stored settings map into validated SDK study settings.
///
/// Unknown indicators, unknown/missing keys, wrong kinds, out-of-range values, invalid choices and
/// indicator-specific constraints all return an error message; nothing panics.
pub fn settings_from_storage(
    catalog: &BuiltinCatalog,
    indicator_id: &str,
    stored: &BTreeMap<String, SettingValue>,
) -> Result<StudySettings, String> {
    let definition = catalog
        .get(indicator_id)
        .ok_or_else(|| format!("unknown study '{indicator_id}'"))?;
    let descriptor = definition.descriptor();
    let mut settings = StudySettings::from_defaults(descriptor);
    for (key, value) in stored {
        let converted = match value {
            SettingValue::Bool(flag) => InputValue::Bool(*flag),
            SettingValue::Int(number) => InputValue::Int(*number),
            SettingValue::Float(number) => InputValue::Float(*number),
            SettingValue::Text(text) => InputValue::Choice(text.clone()),
        };
        settings = settings.with_value(key.clone(), converted);
    }
    validate_study_settings(catalog, indicator_id, &settings)?;
    Ok(settings)
}

/// Draft of the descriptor-driven settings editor dialog.
#[derive(Clone, Debug)]
pub struct StudyEditorState {
    /// Pane slot holding the study.
    pub pane: usize,
    /// Study instance id being edited.
    pub instance_id: String,
    /// Indicator descriptor id.
    pub indicator_id: String,
    /// Draft values keyed by input id.
    pub draft: BTreeMap<String, InputValue>,
    /// Latest validation error shown in the editor, if any.
    pub error: Option<String>,
}

impl StudyEditorState {
    /// Creates an editor draft initialized from an instance's current settings.
    pub fn new(pane: usize, instance: &StudyInstance) -> Self {
        let mut draft = BTreeMap::new();
        for (key, value) in instance.settings.iter() {
            draft.insert(key.to_owned(), value.clone());
        }
        Self {
            pane,
            instance_id: instance.id.clone(),
            indicator_id: instance.indicator_id.clone(),
            draft,
            error: None,
        }
    }

    /// Builds SDK settings from the draft map (without validation).
    pub fn draft_settings(&self) -> StudySettings {
        let mut settings = StudySettings::new();
        for (key, value) in &self.draft {
            settings = settings.with_value(key.clone(), value.clone());
        }
        settings
    }

    /// Replaces the draft with the descriptor defaults.
    pub fn reset_to_defaults(&mut self, descriptor: &IndicatorDescriptor) {
        self.draft.clear();
        for spec in descriptor.inputs() {
            self.draft
                .insert(spec.id().to_owned(), spec.default_value().clone());
        }
        self.error = None;
    }

    /// Validates the draft and updates [`Self::error`]; returns the valid settings.
    pub fn validate(&mut self, catalog: &BuiltinCatalog) -> Result<StudySettings, String> {
        let settings = self.draft_settings();
        match validate_study_settings(catalog, &self.indicator_id, &settings) {
            Ok(_) => {
                self.error = None;
                Ok(settings)
            }
            Err(message) => {
                self.error = Some(message.clone());
                Err(message)
            }
        }
    }

    /// Updates one draft value from a typed input value.
    pub fn set_value(&mut self, input_id: &str, value: InputValue) {
        self.draft.insert(input_id.to_owned(), value);
    }
}

/// Formats a numeric settings draft/value with stable decimals for tests and diagnostics.
pub fn summary_of_settings(settings: &StudySettings) -> String {
    let mut parts = Vec::new();
    for (key, value) in settings.iter() {
        let rendered = match value {
            InputValue::Bool(flag) => flag.to_string(),
            InputValue::Int(number) => number.to_string(),
            InputValue::Float(number) => format!("{number}"),
            InputValue::Choice(choice) => choice.clone(),
        };
        parts.push(format!("{key}={rendered}"));
    }
    parts.join(", ")
}

// ----- legend ---------------------------------------------------------------------------

/// Formats a legend value; `None` (warmup/NaN) renders as `--`.
pub fn format_legend_value(value: Option<f64>, decimals: u32) -> String {
    let places = decimals as usize;
    match value.filter(|value| value.is_finite()) {
        Some(value) => format!("{value:.places$}"),
        None => String::from("--"),
    }
}

/// Builds crosshair-aware legend lines for the studies of a pane.
///
/// Values come from `Chart::legend_info(0)`, which follows the hovered bar when the crosshair is
/// over the pane and the last bar otherwise. Loading studies show `calculating...`, failed
/// studies show `error` and never any stale number; NaN/warmup values render as `--`.
pub fn legend_lines(pane: &PaneRuntime, catalog: &BuiltinCatalog, decimals: u32) -> Vec<String> {
    if pane.studies.is_empty() {
        return Vec::new();
    }
    let info = pane.chart.legend_info(0);
    let mut lines = Vec::new();
    for instance in &pane.studies {
        if !instance.visible {
            continue;
        }
        match &instance.status {
            StudyStatus::Loading => lines.push(format!("{} calculating...", instance.name)),
            StudyStatus::Error(_) => lines.push(format!("{} error", instance.name)),
            StudyStatus::Ready => {
                let Some(descriptor) = catalog.get(&instance.indicator_id).map(|d| d.descriptor())
                else {
                    continue;
                };
                let plot_values: Vec<(String, Option<f64>)> = info
                    .as_ref()
                    .map(|info| {
                        info.plots
                            .iter()
                            .filter(|plot| plot.study_id == instance.id)
                            .map(|plot| (plot.label.clone(), plot.value))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut parts = Vec::new();
                for spec in descriptor.plots() {
                    let value = plot_values
                        .iter()
                        .find(|(label, _)| label == spec.label())
                        .and_then(|(_, value)| *value);
                    let cell = format_legend_value(value, decimals);
                    if descriptor.plots().len() == 1 {
                        parts.push(cell);
                    } else {
                        parts.push(format!("{} {}", spec.label(), cell));
                    }
                }
                if parts.is_empty() {
                    lines.push(instance.name.clone());
                } else if descriptor.plots().len() == 1 {
                    lines.push(format!("{} {}", instance.name, parts[0]));
                } else {
                    lines.push(format!("{}  {}", instance.name, parts.join("  ")));
                }
            }
        }
    }
    lines
}

/// Appends legend overlay items (backing panel + text lines) to a chart display list.
pub fn append_legend_to_list(
    list: &mut DisplayList,
    pane: &PaneRuntime,
    catalog: &BuiltinCatalog,
    decimals: u32,
    theme: &ochart_engine::ChartTheme,
) {
    let lines = legend_lines(pane, catalog, decimals);
    if lines.is_empty() {
        return;
    }
    let Some(plot) = pane.chart.plot_rect(0) else {
        return;
    };
    if plot.w < 60.0 || plot.h < 40.0 {
        return;
    }
    let font = theme.label_font_px.clamp(9.0, 24.0);
    let line_height = (font * 1.75).max(18.0);
    let longest = lines
        .iter()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0) as f32;
    // Conservative advance: the deterministic bitmap font uses a 0.75 em cell while
    // DirectWrite text is narrower, so the plate never clips the legend in headless renders.
    let width = ((longest * font * 1.05) + 24.0)
        .min((plot.w - 12.0).max(60.0))
        .max(60.0);
    let height = line_height * lines.len() as f32 + 8.0;
    let rect = Rect::new(plot.x + 6.0, plot.y + 6.0, width, height);
    let background = Color::rgba(
        theme.pane_background.r,
        theme.pane_background.g,
        theme.pane_background.b,
        214,
    );
    list.rounded_rect(rect, 3.0, Some(background), None);
    let style = TextStyle::new("Segoe UI", font, 400, false);
    for (index, line) in lines.iter().enumerate() {
        let y = rect.y + 4.0 + index as f32 * line_height;
        list.text_with(
            rect.x + 8.0,
            y,
            Some((rect.w - 16.0).max(10.0)),
            line.clone(),
            style.clone(),
            theme.text,
            ochart_render::TextAlign::Left,
            false,
            true,
        );
    }
}

/// Formats the pane's legend lines plus the current status strip text for diagnostics.
pub fn studies_summary(pane: &PaneRuntime) -> String {
    if pane.studies.is_empty() {
        return String::from("No studies");
    }
    let ready = pane
        .studies
        .iter()
        .filter(|study| study.status == StudyStatus::Ready)
        .count();
    let loading = pane
        .studies
        .iter()
        .filter(|study| study.status == StudyStatus::Loading)
        .count();
    let failed = pane
        .studies
        .iter()
        .filter(|study| matches!(study.status, StudyStatus::Error(_)))
        .count();
    let mut parts = vec![format!("{} studies", pane.studies.len())];
    if ready > 0 {
        parts.push(format!("{ready} ready"));
    }
    if loading > 0 {
        parts.push(format!("{loading} calculating"));
    }
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    parts.join(", ")
}

/// Converts descriptor input specs into numeric editor bounds a widget can enforce.
pub fn numeric_input_bounds(spec: &InputSpec) -> (f64, f64, f64, usize) {
    match spec.default_value() {
        InputValue::Int(_) => {
            let min = spec.min().unwrap_or(1.0);
            let max = spec.max().unwrap_or(1_000_000.0);
            let step = spec.step().unwrap_or(1.0).max(1.0);
            (min, max, step, 0)
        }
        _ => {
            let min = spec.min().unwrap_or(-1.0e9);
            let max = spec.max().unwrap_or(1.0e9);
            let step = spec.step().unwrap_or(0.1);
            let decimals = if step >= 1.0 {
                0
            } else if step >= 0.1 {
                1
            } else {
                2
            };
            (min, max, step, decimals)
        }
    }
}

// ----- background worker -----------------------------------------------------------------

/// Execution mode selected for a study compute request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StudyExecMode {
    /// Incremental `IndicatorRuntime` on the study worker thread.
    Runtime,
    /// Deterministic `ComputeSwarm` with the configured worker count and work budget.
    Swarm {
        /// Maximum producer workers (1..=16).
        workers: usize,
        /// Deterministic work-unit budget.
        budget_units: u64,
    },
}

/// One study to compute, carrying the instance id it belongs to.
#[derive(Clone, Debug)]
pub struct StudySpec {
    /// Study instance id within the pane.
    pub instance_id: String,
    /// Built-in indicator descriptor id.
    pub indicator_id: String,
    /// Validated settings.
    pub settings: StudySettings,
}

/// Closed-bar payload carried by a compute request.
///
/// The UI thread never clones the full closed history for an incremental live closed-bar
/// update. The study worker keeps a per-pane mirror of the closed history: history loads,
/// refetches and replay changes send a full [StudyBarsUpdate::Snapshot], while appended
/// closed bars send only [StudyBarsUpdate::Append] with the new bars. The worker syncs its
/// mirror from every request in channel order (even superseded ones) before computing.
pub enum StudyBarsUpdate {
    /// Full closed-history snapshot replacing the worker-side mirror for the pane.
    Snapshot(Arc<Vec<ClosedBar>>),
    /// Closed bars appended to the history the worker already mirrors for the pane.
    Append {
        /// Number of closed bars the worker mirror must hold before this append.
        base_len: usize,
        /// Open time of the last mirrored bar at base_len - 1 (None when base_len is 0).
        anchor: Option<i64>,
        /// Closed bars at indices base_len.. in strictly ascending time order.
        appended: Vec<ClosedBar>,
    },
}

/// Request sent from the UI thread to the study worker.
pub enum StudyRequestMsg {
    /// Compute every study of one pane for a series revision.
    Compute {
        /// Job identifier for supersession checks.
        job_id: u64,
        /// Pane slot.
        pane: usize,
        /// Series identity (cache key).
        series: SeriesKey,
        /// Series revision (increments by one per appended closed bar).
        revision: u64,
        /// Closed bars (full snapshot or append delta for the worker-side mirror).
        bars: StudyBarsUpdate,
        /// Optional provisional forming bar preview.
        forming: Option<FormingBar>,
        /// Execution mode.
        mode: StudyExecMode,
        /// Studies to compute.
        specs: Vec<StudySpec>,
        /// Cooperative cancellation token for the incremental runtime path.
        cancel: CancelToken,
    },
    /// Run the swarm vs single-agent comparison over the given studies and bars.
    Compare {
        /// Request identifier.
        request_id: u64,
        /// Series identity for the study requests.
        series: SeriesKey,
        /// Series revision.
        revision: u64,
        /// Closed bars snapshot shared by all studies.
        bars: Arc<Vec<ClosedBar>>,
        /// Swarm configuration values.
        workers: usize,
        /// Deterministic work-unit budget.
        budget_units: u64,
        /// Studies to compare.
        specs: Vec<StudySpec>,
    },
    /// Stop the worker thread.
    Shutdown,
}

/// Outcome of one study computation.
#[derive(Clone, Debug, PartialEq)]
pub enum StudyOutcome {
    /// Computed plot series in descriptor order.
    Ok(Vec<PlotSeries>),
    /// Error message.
    Err(String),
}

/// Result for one requested study.
#[derive(Clone, Debug, PartialEq)]
pub struct StudyResultItem {
    /// Study instance id.
    pub instance_id: String,
    /// Computed plots or error.
    pub outcome: StudyOutcome,
    /// True when the incremental runtime had to recompute all bars instead of appending.
    pub recomputed: bool,
}

/// Information captured from one compute-swarm run.
#[derive(Clone, Debug, PartialEq)]
pub struct SwarmRunInfo {
    /// Agent log entries in execution order.
    pub logs: Vec<AgentLogEntry>,
    /// Total deterministic cost units spent.
    pub total_cost_units: u64,
    /// True when any item used the single-worker fallback.
    pub fallback_to_single: bool,
    /// Item ids skipped because the work budget was exhausted.
    pub skipped_items: Vec<u64>,
    /// Elapsed wall-clock milliseconds measured on the worker.
    pub elapsed_ms: u64,
    /// Configured worker count.
    pub workers: usize,
    /// Configured work-unit budget.
    pub budget_units: u64,
    /// Number of studies submitted.
    pub items: usize,
}

/// Result of one swarm vs single-agent comparison run.
#[derive(Clone, Debug, PartialEq)]
pub struct SwarmCompareResult {
    /// Studies compared.
    pub items: usize,
    /// Bars per study.
    pub bars: usize,
    /// Measured swarm elapsed milliseconds.
    pub swarm_elapsed_ms: u64,
    /// Measured single-agent elapsed milliseconds.
    pub single_elapsed_ms: u64,
    /// Swarm total cost units.
    pub swarm_cost_units: u64,
    /// Single-agent total cost units.
    pub single_cost_units: u64,
    /// True when every study's plots agree within [`REVIEW_RELATIVE_TOLERANCE`].
    pub equal: bool,
    /// Comparison detail (mismatch description or agreement summary).
    pub detail: String,
    /// Swarm agent logs in execution order.
    pub logs: Vec<AgentLogEntry>,
}

/// Results sent from the study worker back to the UI thread.
pub enum StudyMessage {
    /// Study computation finished (or was cancelled as superseded/stale).
    Done {
        /// Matching job identifier.
        job_id: u64,
        /// Pane slot.
        pane: usize,
        /// Series revision.
        revision: u64,
        /// Per-study results.
        results: Vec<StudyResultItem>,
        /// Swarm run details when the swarm path executed the request.
        swarm: Option<SwarmRunInfo>,
        /// Worker elapsed milliseconds.
        elapsed_ms: u64,
        /// True when the request was superseded before completing.
        cancelled: bool,
    },
    /// The worker-side closed-bar mirror did not match an incremental append; the app should
    /// resubmit the pane's studies with a full snapshot.
    Resync {
        /// Matching job identifier.
        job_id: u64,
        /// Pane slot.
        pane: usize,
        /// Series revision of the rejected request.
        revision: u64,
    },
    /// Swarm vs single comparison finished.
    Compared {
        /// Matching request identifier.
        request_id: u64,
        /// Comparison result.
        result: SwarmCompareResult,
    },
    /// Comparison could not run (for example invalid swarm configuration).
    CompareFailed {
        /// Matching request identifier.
        request_id: u64,
        /// Error message.
        error: String,
    },
}

fn superseded(latest: &[AtomicU64; MAX_PANES], pane: usize, job_id: u64) -> bool {
    latest
        .get(pane)
        .is_some_and(|slot| slot.load(Ordering::SeqCst) != job_id)
}

fn swarm_config(workers: usize, budget_units: u64) -> SwarmConfig {
    SwarmConfig::default()
        .with_max_workers(workers.clamp(1, 16))
        .with_work_budget_units(budget_units.clamp(100, 1_000_000))
}

fn build_items(
    specs: &[StudySpec],
    series: &SeriesKey,
    revision: u64,
    bars: &Arc<Vec<ClosedBar>>,
) -> Vec<WorkItem> {
    specs
        .iter()
        .enumerate()
        .map(|(index, spec)| {
            let request = StudyRequest::new(
                spec.indicator_id.clone(),
                series.clone(),
                spec.settings.clone(),
            );
            WorkItem::new(
                index as u64,
                StudyTask::new(request, revision, Arc::clone(bars)),
            )
        })
        .collect()
}

fn run_swarm(
    specs: &[StudySpec],
    series: &SeriesKey,
    revision: u64,
    bars: &Arc<Vec<ClosedBar>>,
    workers: usize,
    budget_units: u64,
) -> Result<(Vec<StudyResultItem>, SwarmRunInfo), String> {
    let config = swarm_config(workers, budget_units);
    let swarm = ComputeSwarm::new(config.clone()).map_err(|error| error.to_string())?;
    let items = build_items(specs, series, revision, bars);
    let started = Instant::now();
    let report = swarm.run(items);
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut results = Vec::with_capacity(specs.len());
    for (index, spec) in specs.iter().enumerate() {
        let item_id = index as u64;
        let outcome = if let Some(result) = report.results().iter().find(|r| r.item_id() == item_id)
        {
            StudyOutcome::Ok(result.plots().to_vec())
        } else if let Some(failure) = report.errors().iter().find(|e| e.item_id() == item_id) {
            StudyOutcome::Err(format!("compute swarm failed: {}", failure.detail()))
        } else if report.skipped_items().contains(&item_id) {
            StudyOutcome::Err(String::from(
                "compute swarm work budget exhausted before this study ran",
            ))
        } else {
            StudyOutcome::Err(String::from(
                "compute swarm returned no result for this study",
            ))
        };
        results.push(StudyResultItem {
            instance_id: spec.instance_id.clone(),
            outcome,
            recomputed: true,
        });
    }
    let info = SwarmRunInfo {
        logs: report.logs().to_vec(),
        total_cost_units: report.total_cost_units(),
        fallback_to_single: report.fallback_to_single(),
        skipped_items: report.skipped_items().to_vec(),
        elapsed_ms,
        workers: config.max_workers(),
        budget_units: config.work_budget_units(),
        items: specs.len(),
    };
    Ok((results, info))
}

/// Worker-side mirror of one pane's closed history (shared with the study runtime).
struct StudyBarMirror {
    series: SeriesKey,
    bars: Arc<Vec<ClosedBar>>,
}

/// Synchronizes the worker-side closed-bar mirror for the pane from one compute request and
/// returns the mirrored closed history shared with the study runtime.
///
/// Snapshot replaces the mirror (history load, refetch, replay or series change). Append
/// extends the existing mirror when the mirror matches the expected prefix length and anchor,
/// which never clones the history on the UI thread. A mismatch returns Err so the worker can
/// ask the app to resubmit a full snapshot instead of computing over the wrong history.
fn sync_study_bars(
    mirrors: &mut [Option<StudyBarMirror>],
    pane: usize,
    series: &SeriesKey,
    update: StudyBarsUpdate,
) -> Result<Arc<Vec<ClosedBar>>, ()> {
    let Some(slot) = mirrors.get_mut(pane) else {
        return Err(());
    };
    match update {
        StudyBarsUpdate::Snapshot(bars) => {
            *slot = Some(StudyBarMirror {
                series: series.clone(),
                bars: Arc::clone(&bars),
            });
            Ok(bars)
        }
        StudyBarsUpdate::Append {
            base_len,
            anchor,
            appended,
        } => {
            let Some(mirror) = slot.as_mut() else {
                return Err(());
            };
            if mirror.series != *series || mirror.bars.len() != base_len {
                return Err(());
            }
            if mirror.bars.last().map(ClosedBar::time) != anchor {
                return Err(());
            }
            if !appended.is_empty() {
                let mut previous = anchor;
                for bar in &appended {
                    if previous.is_some_and(|last| bar.time() <= last) {
                        return Err(());
                    }
                    previous = Some(bar.time());
                }
                Arc::make_mut(&mut mirror.bars).extend_from_slice(&appended);
            }
            Ok(Arc::clone(&mirror.bars))
        }
    }
}

fn worker_loop(
    receiver: Receiver<StudyRequestMsg>,
    sender: Sender<StudyMessage>,
    hook: Arc<dyn WorkHook>,
    latest: Arc<[AtomicU64; MAX_PANES]>,
) {
    let mut runtime = IndicatorRuntime::new(RuntimeConfig::default()).ok();
    let mut mirrors: Vec<Option<StudyBarMirror>> = (0..MAX_PANES).map(|_| None).collect();
    while let Ok(message) = receiver.recv() {
        match message {
            StudyRequestMsg::Shutdown => break,
            StudyRequestMsg::Compute {
                job_id,
                pane,
                series,
                revision,
                bars,
                forming,
                mode,
                specs,
                cancel,
            } => {
                hook.on_work(WorkKind::Studies);
                let started = Instant::now();
                // Sync the worker-side closed-bar mirror for every request in channel order,
                // including superseded/cancelled ones, so later incremental appends stay valid.
                let bars = match sync_study_bars(&mut mirrors, pane, &series, bars) {
                    Ok(bars) => bars,
                    Err(()) => {
                        let _ = sender.send(StudyMessage::Resync {
                            job_id,
                            pane,
                            revision,
                        });
                        continue;
                    }
                };
                if superseded(&latest, pane, job_id) {
                    let _ = sender.send(StudyMessage::Done {
                        job_id,
                        pane,
                        revision,
                        results: Vec::new(),
                        swarm: None,
                        elapsed_ms: 0,
                        cancelled: true,
                    });
                    continue;
                }
                match mode {
                    StudyExecMode::Swarm {
                        workers,
                        budget_units,
                    } => match run_swarm(&specs, &series, revision, &bars, workers, budget_units) {
                        Ok((results, info)) => {
                            let elapsed_ms =
                                u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                            let cancelled = superseded(&latest, pane, job_id);
                            let _ = sender.send(StudyMessage::Done {
                                job_id,
                                pane,
                                revision,
                                results: if cancelled { Vec::new() } else { results },
                                swarm: Some(info),
                                elapsed_ms,
                                cancelled,
                            });
                        }
                        Err(error) => {
                            let results = specs
                                .iter()
                                .map(|spec| StudyResultItem {
                                    instance_id: spec.instance_id.clone(),
                                    outcome: StudyOutcome::Err(error.clone()),
                                    recomputed: true,
                                })
                                .collect();
                            let _ = sender.send(StudyMessage::Done {
                                job_id,
                                pane,
                                revision,
                                results,
                                swarm: None,
                                elapsed_ms: 0,
                                cancelled: false,
                            });
                        }
                    },
                    StudyExecMode::Runtime => {
                        let Some(runtime) = runtime.as_mut() else {
                            let _ = sender.send(StudyMessage::Done {
                                job_id,
                                pane,
                                revision,
                                results: Vec::new(),
                                swarm: None,
                                elapsed_ms: 0,
                                cancelled: true,
                            });
                            continue;
                        };
                        let mut results = Vec::with_capacity(specs.len());
                        let mut cancelled = false;
                        for spec in &specs {
                            if superseded(&latest, pane, job_id) || cancel.is_cancelled() {
                                cancelled = true;
                                break;
                            }
                            let request = StudyRequest::new(
                                spec.indicator_id.clone(),
                                series.clone(),
                                spec.settings.clone(),
                            );
                            match runtime.apply_with_token(
                                &request,
                                revision,
                                &bars,
                                forming.as_ref(),
                                &cancel,
                            ) {
                                Ok(summary) => {
                                    let recomputed = summary.recomputed();
                                    match runtime.output(&request) {
                                        Some(output) => results.push(StudyResultItem {
                                            instance_id: spec.instance_id.clone(),
                                            outcome: StudyOutcome::Ok(output.plots().to_vec()),
                                            recomputed,
                                        }),
                                        None => results.push(StudyResultItem {
                                            instance_id: spec.instance_id.clone(),
                                            outcome: StudyOutcome::Err(String::from(
                                                "indicator runtime returned no cached output",
                                            )),
                                            recomputed,
                                        }),
                                    }
                                }
                                Err(error) => {
                                    if matches!(error, ochart_indicators::RuntimeError::Cancelled) {
                                        cancelled = true;
                                        break;
                                    }
                                    results.push(StudyResultItem {
                                        instance_id: spec.instance_id.clone(),
                                        outcome: StudyOutcome::Err(error.to_string()),
                                        recomputed: true,
                                    });
                                }
                            }
                        }
                        let elapsed_ms =
                            u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                        let _ = sender.send(StudyMessage::Done {
                            job_id,
                            pane,
                            revision,
                            results: if cancelled { Vec::new() } else { results },
                            swarm: None,
                            elapsed_ms,
                            cancelled: cancelled || superseded(&latest, pane, job_id),
                        });
                    }
                }
            }
            StudyRequestMsg::Compare {
                request_id,
                series,
                revision,
                bars,
                workers,
                budget_units,
                specs,
            } => {
                hook.on_work(WorkKind::Studies);
                let config = swarm_config(workers, budget_units);
                let result = ComputeSwarm::new(config.clone()).map_err(|error| error.to_string());
                let message = match result {
                    Err(error) => StudyMessage::CompareFailed { request_id, error },
                    Ok(swarm) => {
                        let items = build_items(&specs, &series, revision, &bars);
                        let started = Instant::now();
                        let swarm_report = swarm.run(items.clone());
                        let swarm_elapsed_ms =
                            u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                        let started = Instant::now();
                        let single_report = swarm.run_single(&items);
                        let single_elapsed_ms =
                            u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                        let mut equal = specs.len() == swarm_report.results().len()
                            && specs.len() == single_report.results().len();
                        let mut detail = String::new();
                        if !equal {
                            detail = format!(
                                "result count mismatch: {} studies, swarm produced {}, single produced {}",
                                specs.len(),
                                swarm_report.results().len(),
                                single_report.results().len()
                            );
                        } else {
                            for item_id in 0..specs.len() as u64 {
                                let swarm_plots = swarm_report
                                    .results()
                                    .iter()
                                    .find(|item| item.item_id() == item_id)
                                    .map(|item| item.plots())
                                    .unwrap_or(&[]);
                                let single_plots = single_report
                                    .results()
                                    .iter()
                                    .find(|item| item.item_id() == item_id)
                                    .map(|item| item.plots())
                                    .unwrap_or(&[]);
                                if let Err(mismatch) = plots_agree(
                                    single_plots,
                                    swarm_plots,
                                    REVIEW_RELATIVE_TOLERANCE,
                                ) {
                                    equal = false;
                                    detail = format!(
                                        "study {} mismatch: {mismatch}",
                                        specs
                                            .get(item_id as usize)
                                            .map(|spec| spec.instance_id.as_str())
                                            .unwrap_or("?")
                                    );
                                    break;
                                }
                            }
                            if equal {
                                detail = format!(
                                    "all {} studies agree within relative tolerance {REVIEW_RELATIVE_TOLERANCE:e}",
                                    specs.len()
                                );
                            }
                        }
                        StudyMessage::Compared {
                            request_id,
                            result: SwarmCompareResult {
                                items: specs.len(),
                                bars: bars.len(),
                                swarm_elapsed_ms,
                                single_elapsed_ms,
                                swarm_cost_units: swarm_report.total_cost_units(),
                                single_cost_units: single_report.total_cost_units(),
                                equal,
                                detail,
                                logs: swarm_report.logs().to_vec(),
                            },
                        }
                    }
                };
                if sender.send(message).is_err() {
                    break;
                }
            }
        }
    }
}

/// Owns the study worker thread, its channels and the per-pane latest-job slots.
pub struct StudyManager {
    sender: Sender<StudyRequestMsg>,
    receiver: Receiver<StudyMessage>,
    latest: Arc<[AtomicU64; MAX_PANES]>,
    handle: Option<JoinHandle<()>>,
}

impl StudyManager {
    /// Spawns the named `ochart-studies` worker thread.
    pub fn spawn(hook: Arc<dyn WorkHook>) -> Result<Self, String> {
        let (request_tx, request_rx) = mpsc::channel::<StudyRequestMsg>();
        let (result_tx, result_rx) = mpsc::channel::<StudyMessage>();
        let latest: Arc<[AtomicU64; MAX_PANES]> =
            Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let worker_latest = Arc::clone(&latest);
        let handle = thread::Builder::new()
            .name(String::from("ochart-studies"))
            .spawn(move || worker_loop(request_rx, result_tx, hook, worker_latest))
            .map_err(|error| format!("failed to spawn study worker thread: {error}"))?;
        Ok(Self {
            sender: request_tx,
            receiver: result_rx,
            latest,
            handle: Some(handle),
        })
    }

    /// Marks `job_id` as the latest job for `pane`, superseding earlier jobs.
    pub fn set_latest(&self, pane: usize, job_id: u64) {
        if let Some(slot) = self.latest.get(pane) {
            slot.store(job_id, Ordering::SeqCst);
        }
    }

    /// Sends a compute request (`send` returns false when the worker has stopped).
    pub fn request_compute(&self, request: StudyRequestMsg) -> bool {
        self.sender.send(request).is_ok()
    }

    /// Drains finished study messages without blocking.
    pub fn poll(&self) -> Vec<StudyMessage> {
        self.receiver.try_iter().collect()
    }

    /// Sends shutdown and joins the study worker so an in-flight compute or comparison (bounded
    /// by the queued request and the swarm task timeout) completes before exit.
    pub fn shutdown_and_join(&mut self) {
        let _ = self.sender.send(StudyRequestMsg::Shutdown);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for StudyManager {
    fn drop(&mut self) {
        self.shutdown_and_join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochart_core::Timeframe;

    fn series(venue: &str) -> SeriesKey {
        SeriesKey::new(venue, "BTCUSDT", Timeframe::M1).expect("series")
    }

    fn bar(minute: i64, close: f64) -> ClosedBar {
        ClosedBar::new(minute * 60_000, close, close + 1.0, close - 1.0, close, 1.0).expect("bar")
    }

    #[test]
    fn sync_study_bars_snapshots_and_appends_without_full_copies() {
        let binance = series("BINANCE");
        let coinbase = series("COINBASE");
        let mut mirrors: Vec<Option<StudyBarMirror>> = (0..MAX_PANES).map(|_| None).collect();
        // Append without a snapshot is rejected.
        assert!(
            sync_study_bars(
                &mut mirrors,
                0,
                &binance,
                StudyBarsUpdate::Append {
                    base_len: 0,
                    anchor: None,
                    appended: vec![bar(0, 100.0)],
                },
            )
            .is_err()
        );
        let snapshot = Arc::new(vec![bar(0, 100.0), bar(1, 101.0)]);
        let synced = sync_study_bars(
            &mut mirrors,
            0,
            &binance,
            StudyBarsUpdate::Snapshot(Arc::clone(&snapshot)),
        )
        .expect("snapshot");
        assert!(
            Arc::ptr_eq(&synced, &snapshot),
            "snapshot shared without copying"
        );
        // Append extends the mirror in place and shares the same history buffer.
        let appended = sync_study_bars(
            &mut mirrors,
            0,
            &binance,
            StudyBarsUpdate::Append {
                base_len: 2,
                anchor: Some(60_000),
                appended: vec![bar(2, 102.0)],
            },
        )
        .expect("append");
        assert_eq!(appended.len(), 3);
        assert_eq!(appended[2].close(), 102.0);
        // Wrong base length, anchor or ordering is rejected; other panes/series are isolated.
        assert!(
            sync_study_bars(
                &mut mirrors,
                0,
                &binance,
                StudyBarsUpdate::Append {
                    base_len: 1,
                    anchor: Some(60_000),
                    appended: vec![bar(3, 103.0)],
                },
            )
            .is_err()
        );
        assert!(
            sync_study_bars(
                &mut mirrors,
                0,
                &binance,
                StudyBarsUpdate::Append {
                    base_len: 2,
                    anchor: Some(0),
                    appended: vec![bar(3, 103.0)],
                },
            )
            .is_err()
        );
        assert!(
            sync_study_bars(
                &mut mirrors,
                0,
                &binance,
                StudyBarsUpdate::Append {
                    base_len: 3,
                    anchor: Some(120_000),
                    appended: vec![bar(2, 104.0)],
                },
            )
            .is_err()
        );
        assert!(
            sync_study_bars(
                &mut mirrors,
                0,
                &coinbase,
                StudyBarsUpdate::Append {
                    base_len: 3,
                    anchor: Some(120_000),
                    appended: vec![bar(3, 103.0)],
                },
            )
            .is_err()
        );
        assert!(
            sync_study_bars(
                &mut mirrors,
                1,
                &binance,
                StudyBarsUpdate::Append {
                    base_len: 0,
                    anchor: None,
                    appended: vec![bar(0, 100.0)],
                },
            )
            .is_err()
        );
        // Empty append at the current length is a cheap no-op.
        let same = sync_study_bars(
            &mut mirrors,
            0,
            &binance,
            StudyBarsUpdate::Append {
                base_len: 3,
                anchor: Some(120_000),
                appended: Vec::new(),
            },
        )
        .expect("empty append");
        assert_eq!(same.len(), 3);
        // A new snapshot replaces the mirror (history refetch / replay).
        let replaced = Arc::new(vec![bar(10, 200.0)]);
        let synced = sync_study_bars(
            &mut mirrors,
            0,
            &binance,
            StudyBarsUpdate::Snapshot(Arc::clone(&replaced)),
        )
        .expect("replace");
        assert!(Arc::ptr_eq(&synced, &replaced));
        assert_eq!(mirrors[0].as_ref().map(|m| m.bars.len()), Some(1));
    }
}
