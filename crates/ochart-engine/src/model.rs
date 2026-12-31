//! Chart data model: panes, price series and study plots.

use ochart_core::{ClosedBar, FormingBar};
use ochart_render::Color;

use crate::scale::{PriceScale, TimeScale};

/// Stable identifier of a pane inside a chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(pub u32);

/// How a price series is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SeriesKind {
    /// Candlesticks with optional volume histogram.
    #[default]
    Candles,
    /// Open-high-low-close bars.
    Ohlc,
    /// Close-price line.
    Line,
    /// Close-price line with a filled area below it.
    Area,
}

impl SeriesKind {
    /// All series kinds in display order.
    pub const ALL: [Self; 4] = [Self::Candles, Self::Ohlc, Self::Line, Self::Area];

    /// Human-readable name for menus and tests.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Candles => "Candles",
            Self::Ohlc => "OHLC",
            Self::Line => "Line",
            Self::Area => "Area",
        }
    }

    /// True when the renderer draws volume columns by default.
    pub const fn default_volume(self) -> bool {
        matches!(self, Self::Candles | Self::Ohlc)
    }
}

/// One bar flattened for readouts, crosshairs, legends and drawing snapping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarData {
    /// Bar open time in UTC epoch milliseconds.
    pub time: i64,
    /// Opening price.
    pub open: f64,
    /// Highest price.
    pub high: f64,
    /// Lowest price.
    pub low: f64,
    /// Closing (or latest forming) price.
    pub close: f64,
    /// Volume.
    pub volume: f64,
    /// True when this sample comes from a provisional forming bar.
    pub forming: bool,
}

impl BarData {
    fn from_closed(bar: &ClosedBar) -> Self {
        Self {
            time: bar.time(),
            open: bar.open(),
            high: bar.high(),
            low: bar.low(),
            close: bar.close(),
            volume: bar.volume(),
            forming: false,
        }
    }

    fn from_forming(bar: &FormingBar) -> Self {
        Self {
            time: bar.time(),
            open: bar.open(),
            high: bar.high(),
            low: bar.low(),
            close: bar.close(),
            volume: bar.volume(),
            forming: true,
        }
    }

    /// True when close is at or above open.
    pub fn is_up(&self) -> bool {
        self.close >= self.open
    }

    /// Returns the price among open, high, low and close closest to `price`.
    pub fn nearest_ohlc(&self, price: f64) -> f64 {
        let mut best = self.open;
        let mut best_distance = (self.open - price).abs();
        for candidate in [self.high, self.low, self.close] {
            let distance = (candidate - price).abs();
            if distance < best_distance {
                best = candidate;
                best_distance = distance;
            }
        }
        best
    }
}

/// Price series drawn in a pane: closed history plus an optional forming bar.
///
/// Bars are stored in ascending time order with unique timestamps (the invariant enforced by
/// `ochart-core`). The forming bar, when present, always occupies the slot after the last closed
/// bar; it never enters `bars`.
#[derive(Debug, Clone)]
pub struct SeriesData {
    /// Short identifier shown in legends (for example `"DEMO:BTCUSD"` or a display symbol).
    pub key: String,
    /// Series renderer style.
    pub kind: SeriesKind,
    /// Monotonic revision bumped on every in-place series mutation.
    ///
    /// The engine display-list cache uses this to detect bar replacements that preserve the
    /// bar count, last sample and forming bar (for example gap-heal history merges).
    pub revision: u64,
    /// Closed bars in ascending time order.
    pub bars: Vec<ClosedBar>,
    /// Optional provisional forming bar after the last closed bar.
    pub forming: Option<FormingBar>,
    /// Stroke color for line/area series; `None` uses `theme.series[0]`.
    pub color: Option<Color>,
    /// Draw the volume histogram in the bottom fifth of the main plot.
    pub show_volume: bool,
    /// When false the series is not drawn (the pane still renders).
    pub visible: bool,
    /// When true bar open times are irregular (tick bars) and time-to-index mapping
    /// interpolates between the actual bar slot times instead of assuming constant spacing.
    pub irregular_time: bool,
}

impl SeriesData {
    /// Creates a visible series with default volume visibility for its kind.
    pub fn new(key: impl Into<String>, kind: SeriesKind, bars: Vec<ClosedBar>) -> Self {
        Self {
            key: key.into(),
            kind,
            revision: 0,
            bars,
            forming: None,
            color: None,
            show_volume: kind.default_volume(),
            visible: true,
            irregular_time: false,
        }
    }

    /// Sets the stroke color for line and area series.
    pub fn with_color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Enables or disables the volume histogram.
    pub fn with_volume(mut self, show: bool) -> Self {
        self.show_volume = show;
        self
    }

    /// Marks the series as having irregular bar times (tick bars) so time/index mapping
    /// interpolates between the actual bar times.
    pub fn with_irregular_time(mut self, irregular: bool) -> Self {
        self.irregular_time = irregular;
        self
    }

    /// Attaches or removes the forming bar.
    pub fn with_forming(mut self, forming: Option<FormingBar>) -> Self {
        self.forming = forming;
        self
    }

    /// Number of closed bars.
    pub fn len(&self) -> usize {
        self.bars.len()
    }

    /// True when there are no closed bars (a forming bar may still exist).
    pub fn is_empty(&self) -> bool {
        self.bars.is_empty()
    }

    /// Number of bar slots including the forming bar.
    pub fn total_slots(&self) -> usize {
        self.bars.len() + usize::from(self.forming.is_some())
    }

    /// Sample for a bar slot (closed bars first, then the forming slot).
    pub fn sample_at(&self, index: usize) -> Option<BarData> {
        if let Some(bar) = self.bars.get(index) {
            return Some(BarData::from_closed(bar));
        }
        if index == self.bars.len() {
            return self.forming.as_ref().map(BarData::from_forming);
        }
        None
    }

    /// Last bar slot sample: the forming bar if present, otherwise the last closed bar.
    pub fn last_sample(&self) -> Option<BarData> {
        if let Some(forming) = &self.forming {
            return Some(BarData::from_forming(forming));
        }
        self.bars.last().map(BarData::from_closed)
    }

    /// Last traded price: forming close if present, otherwise last closed close.
    pub fn last_price(&self) -> Option<f64> {
        self.last_sample().map(|bar| bar.close)
    }

    /// Open time of the last bar slot.
    pub fn last_time(&self) -> Option<i64> {
        self.last_sample().map(|bar| bar.time)
    }

    /// Appends one closed bar in place (amortized O(1), never clones the closed history).
    ///
    /// The bar must be strictly newer than the last closed bar; otherwise the series is left
    /// unchanged and `false` is returned. When a forming bar is present at or before the new
    /// closed bar's open time it is finalized (cleared), so the closed bar replaces it exactly
    /// once. A forming bar newer than the closed bar is kept.
    pub fn push_closed(&mut self, bar: ClosedBar) -> bool {
        if self
            .bars
            .last()
            .is_some_and(|last| bar.time() <= last.time())
        {
            return false;
        }
        self.bars.push(bar);
        if self
            .forming
            .is_some_and(|forming| forming.time() <= bar.time())
        {
            self.forming = None;
        }
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Appends closed bars strictly newer than the current last closed bar, in order, in place.
    ///
    /// Stops at the first bar whose open time is not newer than the previous last closed bar;
    /// that bar and any later ones are ignored. Returns the number of bars appended.
    pub fn extend_closed(&mut self, bars: &[ClosedBar]) -> usize {
        let mut added = 0;
        for bar in bars {
            if !self.push_closed(*bar) {
                break;
            }
            added += 1;
        }
        added
    }

    /// Replaces the provisional forming bar in place (O(1)); `None` clears it.
    ///
    /// No closed history is cloned or reallocated. Callers that come from a validated
    /// `SeriesStore` pass the store's current forming bar.
    pub fn set_forming(&mut self, forming: Option<FormingBar>) {
        if self.forming != forming {
            self.forming = forming;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Replaces the closed history in place and bumps [`SeriesData::revision`].
    ///
    /// Used by gap-heal and history replacement paths that must not silently leave a stale
    /// cached display list when a same-length replacement changes interior bars.
    pub fn replace_bars(&mut self, bars: Vec<ClosedBar>) {
        self.bars = bars;
        self.revision = self.revision.wrapping_add(1);
    }
}

/// Where a study plot is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PlotPlacement {
    /// Drawn over the main price plot using the pane's price scale.
    #[default]
    Overlay,
    /// Drawn in an own sub-pane below the main plot, grouped by `study_id`, with its own scale.
    OwnPane,
}

/// How a study plot is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PlotKind {
    /// Connected line with gaps at non-finite values.
    #[default]
    Line,
    /// Histogram bars from the zero baseline.
    Histogram,
    /// Line with a translucent fill down to the zero baseline (or plot bottom for overlays).
    Area,
    /// Small square markers at each finite value.
    Dots,
}

/// One plot series produced by a study.
///
/// `values` is aligned by bar index with the pane's closed bars; `NaN` or missing entries mean
/// "no value" (warmup or gap) and are skipped by renderers and auto-fit.
#[derive(Debug, Clone)]
pub struct StudyPlot {
    /// Identifier of the owning study (own-pane plots with the same id share one sub-pane).
    pub study_id: String,
    /// Identifier of the plot inside the study.
    pub plot_id: String,
    /// Display label for legends.
    pub label: String,
    /// Overlay in the price pane or own sub-pane.
    pub placement: PlotPlacement,
    /// Renderer style.
    pub kind: PlotKind,
    /// Plot color.
    pub color: Color,
    /// Values aligned to closed bars; non-finite entries are skipped.
    pub values: Vec<f64>,
    /// When false the plot is not drawn.
    pub visible: bool,
}

impl StudyPlot {
    /// Creates a visible plot.
    pub fn new(
        study_id: impl Into<String>,
        plot_id: impl Into<String>,
        label: impl Into<String>,
        placement: PlotPlacement,
        kind: PlotKind,
        color: Color,
        values: Vec<f64>,
    ) -> Self {
        Self {
            study_id: study_id.into(),
            plot_id: plot_id.into(),
            label: label.into(),
            placement,
            kind,
            color,
            values,
            visible: true,
        }
    }

    /// Creates a visible overlay plot.
    #[allow(clippy::too_many_arguments)]
    pub fn overlay(
        study_id: impl Into<String>,
        plot_id: impl Into<String>,
        label: impl Into<String>,
        kind: PlotKind,
        color: Color,
        values: Vec<f64>,
    ) -> Self {
        Self::new(
            study_id,
            plot_id,
            label,
            PlotPlacement::Overlay,
            kind,
            color,
            values,
        )
    }

    /// Creates a visible own-pane plot.
    #[allow(clippy::too_many_arguments)]
    pub fn own_pane(
        study_id: impl Into<String>,
        plot_id: impl Into<String>,
        label: impl Into<String>,
        kind: PlotKind,
        color: Color,
        values: Vec<f64>,
    ) -> Self {
        Self::new(
            study_id,
            plot_id,
            label,
            PlotPlacement::OwnPane,
            kind,
            color,
            values,
        )
    }

    /// Enables or disables drawing of this plot.
    pub fn with_visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    /// Finite value at `index`, or `None` for warmup, gaps or out-of-range indices.
    pub fn value_at(&self, index: usize) -> Option<f64> {
        self.values
            .get(index)
            .copied()
            .filter(|value| value.is_finite())
    }
}

/// One chart pane: a price series with its scales and study plots.
#[derive(Debug, Clone)]
pub struct PaneModel {
    /// Stable pane identifier.
    pub id: PaneId,
    /// Pane title shown by the app (for example `"DEMO:BTCUSD 1m"`).
    pub title: String,
    /// Main price series.
    pub series: SeriesData,
    /// Study plots drawn in this pane (overlays and own-pane groups).
    pub studies: Vec<StudyPlot>,
    /// Main price scale (auto-fit or manual, linear or logarithmic).
    pub price_scale: PriceScale,
    /// Time scale. Charts keep all panes' time scales synchronized when `Chart::sync_time` is true.
    pub time_scale: TimeScale,
    /// Relative height share when the chart splits its area between panes (must be > 0).
    pub height_weight: f32,
}

impl PaneModel {
    /// Creates a pane with auto price scale, default time scale and a height weight of 1.
    pub fn new(id: PaneId, title: impl Into<String>, series: SeriesData) -> Self {
        Self {
            id,
            title: title.into(),
            series,
            studies: Vec::new(),
            price_scale: PriceScale::default(),
            time_scale: TimeScale::default(),
            height_weight: 1.0,
        }
    }

    /// Appends a study plot.
    pub fn add_study(&mut self, plot: StudyPlot) {
        self.studies.push(plot);
    }

    /// Removes every plot belonging to `study_id`, returning how many were removed.
    pub fn remove_study(&mut self, study_id: &str) -> usize {
        let before = self.studies.len();
        self.studies.retain(|plot| plot.study_id != study_id);
        before - self.studies.len()
    }

    /// Distinct `study_id` values of visible own-pane plots in first-appearance order.
    ///
    /// Hidden plots do not reserve space: when every own-pane plot of a study is hidden, its
    /// sub-pane is released and the remaining plots regain the height.
    pub fn own_pane_study_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for plot in &self.studies {
            if plot.visible
                && plot.placement == PlotPlacement::OwnPane
                && !ids
                    .iter()
                    .any(|existing: &String| existing == &plot.study_id)
            {
                ids.push(plot.study_id.clone());
            }
        }
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(time: i64, close: f64) -> ClosedBar {
        ClosedBar::new(time, close - 0.5, close + 1.0, close - 1.0, close, 10.0).expect("bar")
    }

    #[test]
    fn series_combines_closed_and_forming_slots() {
        let mut series = SeriesData::new(
            "DEMO:BTCUSD",
            SeriesKind::Candles,
            vec![bar(0, 100.0), bar(60_000, 101.0)],
        );
        assert_eq!(series.len(), 2);
        assert!(!series.is_empty());
        assert_eq!(series.total_slots(), 2);
        assert!(series.show_volume, "candles show volume by default");
        assert!(series.visible);
        assert_eq!(series.last_price(), Some(101.0));
        let closed = series.sample_at(1).expect("closed bar");
        assert_eq!(closed.time, 60_000);
        assert!(!closed.forming);
        assert!(closed.is_up());
        assert_eq!(closed.nearest_ohlc(100.9), 101.0);
        assert_eq!(closed.nearest_ohlc(100.7), 100.5);
        assert!(series.sample_at(2).is_none());
        let forming = FormingBar::new(120_000, 101.0, 102.0, 100.0, 100.2, 3.0).expect("forming");
        series = series.with_forming(Some(forming));
        assert_eq!(series.len(), 2);
        assert_eq!(series.total_slots(), 3);
        let slot = series.sample_at(2).expect("forming slot");
        assert!(slot.forming);
        assert_eq!(slot.close, 100.2);
        assert_eq!(series.last_price(), Some(100.2));
        assert_eq!(series.last_time(), Some(120_000));
        assert!(!series.sample_at(3).is_some());

        let line = SeriesData::new("L", SeriesKind::Line, Vec::new());
        assert!(line.is_empty());
        assert!(!line.show_volume);
        assert_eq!(line.last_price(), None);
        assert_eq!(line.last_time(), None);
        assert_eq!(SeriesKind::ALL.len(), 4);
        assert_eq!(SeriesKind::Ohlc.label(), "OHLC");
        assert!(!SeriesKind::Area.default_volume());
    }

    #[test]
    fn forming_only_series_still_has_a_slot() {
        let forming = FormingBar::new(0, 10.0, 11.0, 9.0, 10.5, 1.0).expect("forming");
        let series = SeriesData::new("F", SeriesKind::Line, Vec::new()).with_forming(Some(forming));
        assert!(series.is_empty());
        assert_eq!(series.total_slots(), 1);
        assert_eq!(series.sample_at(0).map(|bar| bar.close), Some(10.5));
        assert_eq!(series.last_price(), Some(10.5));
    }

    #[test]
    fn push_closed_and_extend_closed_update_in_place_and_finalize_forming() {
        let mut series = SeriesData::new("S", SeriesKind::Candles, vec![bar(0, 100.0)]);
        let forming = FormingBar::new(60_000, 100.5, 101.0, 100.0, 100.8, 2.0).expect("forming");
        series.set_forming(Some(forming));
        assert_eq!(series.forming, Some(forming));
        // A closed bar for the same bucket finalizes the forming bar exactly once.
        assert!(series.push_closed(bar(60_000, 101.0)));
        assert_eq!(series.len(), 2);
        assert_eq!(series.forming, None);
        // Duplicate or older closed bars are refused without changing the series.
        assert!(!series.push_closed(bar(60_000, 102.0)));
        assert!(!series.push_closed(bar(0, 99.0)));
        assert_eq!(series.len(), 2);
        assert_eq!(series.bars[1].close(), 101.0);
        // A forming bar newer than the closed history survives closed appends.
        let newer = FormingBar::new(180_000, 101.0, 102.0, 100.0, 101.5, 1.0).expect("forming");
        series.set_forming(Some(newer));
        series.bars.reserve(8);
        let buffer = series.bars.as_ptr();
        assert_eq!(
            series.extend_closed(&[bar(120_000, 102.0), bar(180_000, 103.0)]),
            2
        );
        assert_eq!(
            series.bars.as_ptr(),
            buffer,
            "in-place append reuses the reserved history buffer (no reallocation/rebuild)"
        );
        assert_eq!(series.len(), 4);
        assert_eq!(series.forming, None, "closed bar at 180000 finalized it");
        assert_eq!(series.bars[3].close(), 103.0);
        // extend_closed stops at the first non-newer bar and appends nothing after it.
        assert_eq!(
            series.extend_closed(&[
                bar(240_000, 104.0),
                bar(180_000, 105.0),
                bar(300_000, 106.0)
            ]),
            1
        );
        assert_eq!(series.len(), 5);
        assert_eq!(series.bars[4].close(), 104.0);
        // set_forming replaces and clears the provisional slot without touching closed bars.
        series.set_forming(Some(newer));
        assert_eq!(series.total_slots(), 6);
        series.set_forming(None);
        assert_eq!(series.total_slots(), 5);
        assert_eq!(series.last_price(), Some(104.0));
    }

    #[test]
    fn pane_helpers_group_own_pane_studies_and_remove_them() {
        let series = SeriesData::new("S", SeriesKind::Line, vec![bar(0, 10.0)]);
        let mut pane = PaneModel::new(PaneId(7), "Pane", series);
        assert_eq!(pane.height_weight, 1.0);
        pane.add_study(StudyPlot::overlay(
            "sma",
            "sma20",
            "SMA 20",
            PlotKind::Line,
            Color::WHITE,
            vec![f64::NAN, 10.0],
        ));
        pane.add_study(StudyPlot::own_pane(
            "rsi",
            "rsi",
            "RSI",
            PlotKind::Line,
            Color::WHITE,
            vec![55.0],
        ));
        pane.add_study(StudyPlot::own_pane(
            "rsi",
            "signal",
            "Signal",
            PlotKind::Line,
            Color::WHITE,
            vec![50.0],
        ));
        pane.add_study(StudyPlot::own_pane(
            "macd",
            "hist",
            "Histogram",
            PlotKind::Histogram,
            Color::WHITE,
            vec![0.5],
        ));
        assert_eq!(pane.own_pane_study_ids(), vec!["rsi", "macd"]);
        assert_eq!(pane.studies[0].value_at(0), None);
        assert_eq!(pane.studies[0].value_at(1), Some(10.0));
        assert_eq!(pane.studies[0].value_at(9), None);
        pane.studies[0].visible = false;
        assert_eq!(pane.remove_study("rsi"), 2);
        assert_eq!(pane.studies.len(), 2);
        assert_eq!(pane.own_pane_study_ids(), vec!["macd"]);
        // Hiding the remaining own-pane plots releases the sub-pane too.
        for plot in &mut pane.studies {
            if plot.study_id == "macd" {
                plot.visible = false;
            }
        }
        assert!(pane.own_pane_study_ids().is_empty());
        for plot in &mut pane.studies {
            if plot.study_id == "macd" {
                plot.visible = true;
            }
        }
        assert_eq!(pane.own_pane_study_ids(), vec!["macd"]);
        assert_eq!(pane.remove_study("missing"), 0);
    }
}
