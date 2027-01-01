//! Chart layout: splits the chart area into panes, plots, price axis columns, own-pane study
//! sub-plots, splitters and the shared time axis.

use ochart_core::format::{decimals_for_range, format_price};
use ochart_render::{Point, Rect};

use crate::chart::Chart;
use crate::model::{PaneId, PaneModel, PlotKind, PlotPlacement};
use crate::scale::PriceScale;
use crate::ticks::{MAX_PRICE_TICKS, price_ticks};

/// Horizontal padding reserved inside the price-axis column for label text (2 px left inset
/// plus 6 px right inset, mirroring the renderer's label layout box).
const AXIS_LABEL_PADDING: f32 = 8.0;
/// Conservative per-character advance of axis digits as a fraction of the axis font size. At the
/// default 11 px font (and 68 px axis) this fits 10-character labels such as `0.00000391`
/// without widening the default layout.
const AXIS_LABEL_ADVANCE_EM: f32 = 0.545;
/// Maximum widening passes when a pane needs a wider price axis for its labels.
const AXIS_WIDTH_PASSES: usize = 4;

/// Minimum height of a top-level pane when the area has room for it.
pub const MIN_PANE_HEIGHT: f32 = 72.0;

/// Layout of one own-pane study group inside a pane.
#[derive(Debug, Clone, PartialEq)]
pub struct StudyPaneLayout {
    /// Study identifier shared by the plots in this sub-pane.
    pub study_id: String,
    /// Plot rectangle of the sub-pane (excludes the price axis column).
    pub rect: Rect,
    /// Auto-fitted value scale used for this group.
    pub scale: PriceScale,
}

/// Layout of one top-level pane.
#[derive(Debug, Clone, PartialEq)]
pub struct PaneLayout {
    /// Index of the pane in `Chart::panes`.
    pub pane_index: usize,
    /// Stable pane identifier.
    pub pane_id: PaneId,
    /// Full pane bounds including the price axis column.
    pub bounds: Rect,
    /// Main price plot rectangle (excludes the price axis column and own-pane sub-plots).
    pub main_plot: Rect,
    /// Price axis column aligned with `main_plot`.
    pub price_axis: Rect,
    /// Own-pane study sub-plots stacked below the main plot.
    pub sub_plots: Vec<StudyPaneLayout>,
    /// Shared time axis strip below this pane; only set for the bottom-most pane.
    pub time_axis: Option<Rect>,
}

/// Complete layout of a chart area.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartLayout {
    /// Sanitized chart area.
    pub area: Rect,
    /// Per-pane layout in chart order.
    pub plots: Vec<PaneLayout>,
    /// Shared time axis strip at the bottom of the area (zero height when the area is empty).
    pub time_axis: Rect,
    /// Drag strips between adjacent panes (`plots.len() - 1` entries).
    pub splitters: Vec<Rect>,
}

impl ChartLayout {
    /// Pane whose full bounds (including its price axis) contain `pixel`.
    pub fn pane_at(&self, pixel: Point) -> Option<usize> {
        self.plots
            .iter()
            .position(|plot| plot.bounds.contains(pixel.x, pixel.y))
    }

    /// Main plot rectangle of a pane.
    pub fn plot_rect(&self, pane_index: usize) -> Option<Rect> {
        self.plots.get(pane_index).map(|plot| plot.main_plot)
    }

    /// Splitter whose drag strip (expanded vertically by `tolerance` pixels) contains `pixel`.
    pub fn splitter_at(&self, pixel: Point, tolerance: f32) -> Option<usize> {
        let tolerance = if tolerance.is_finite() {
            tolerance.max(0.0)
        } else {
            0.0
        };
        self.splitters.iter().position(|splitter| {
            pixel.x >= splitter.x
                && pixel.x < splitter.right()
                && pixel.y >= splitter.y - tolerance
                && pixel.y < splitter.bottom() + tolerance
        })
    }

    /// Main plot rectangle containing `pixel` (ignores axis columns and sub-plots).
    pub fn main_plot_at(&self, pixel: Point) -> Option<usize> {
        self.plots
            .iter()
            .position(|plot| plot.main_plot.contains(pixel.x, pixel.y))
    }

    /// True when `pixel` lies in the main plot or any own-pane sub-plot (the pannable region).
    pub fn in_plot_region(&self, pane_index: usize, pixel: Point) -> bool {
        let Some(plot) = self.plots.get(pane_index) else {
            return false;
        };
        plot.main_plot.contains(pixel.x, pixel.y)
            || plot
                .sub_plots
                .iter()
                .any(|sub| sub.rect.contains(pixel.x, pixel.y))
    }
}

/// Divides `content_height` between panes by weight while respecting `min_height` where there is
/// enough room. Panes whose proportional share falls below the minimum are pinned to the minimum
/// and the rest is redistributed by weight; if the content is too short for every minimum the
/// height is split equally.
pub(crate) fn distribute_heights(
    content_height: f32,
    weights: &[f32],
    min_height: f32,
) -> Vec<f32> {
    let count = weights.len();
    if count == 0 {
        return Vec::new();
    }
    let content = if content_height.is_finite() {
        content_height.max(0.0)
    } else {
        0.0
    };
    let minimum = if min_height.is_finite() {
        min_height.max(0.0)
    } else {
        0.0
    };
    let sanitized: Vec<f32> = weights
        .iter()
        .map(|weight| {
            if weight.is_finite() && *weight > 0.0 {
                *weight
            } else {
                1.0
            }
        })
        .collect();
    let mut heights = vec![0.0f32; count];
    if content <= 0.0 {
        return heights;
    }
    if content < minimum * count as f32 {
        let share = content / count as f32;
        return vec![share; count];
    }
    let mut active = vec![true; count];
    let mut remaining = content;
    let mut remaining_weight: f32 = sanitized.iter().sum();
    loop {
        let active_count = active.iter().filter(|&&flag| flag).count();
        if active_count == 0 || remaining <= 0.0 {
            break;
        }
        if remaining_weight <= 0.0 {
            let share = remaining / active_count as f32;
            for (index, height) in heights.iter_mut().enumerate() {
                if active[index] {
                    *height = share;
                }
            }
            break;
        }
        let mut pinned: Vec<usize> = Vec::new();
        for index in 0..count {
            if !active[index] {
                continue;
            }
            let share = remaining * sanitized[index] / remaining_weight;
            if share < minimum {
                pinned.push(index);
            }
        }
        if pinned.is_empty() {
            for index in 0..count {
                if active[index] {
                    heights[index] = remaining * sanitized[index] / remaining_weight;
                }
            }
            break;
        }
        if remaining < minimum * active_count as f32 {
            let share = remaining / active_count as f32;
            for index in 0..count {
                if active[index] {
                    heights[index] = share;
                }
            }
            break;
        }
        for index in pinned {
            active[index] = false;
            heights[index] = minimum;
            remaining -= minimum;
            remaining_weight -= sanitized[index];
        }
        remaining = remaining.max(0.0);
        remaining_weight = remaining_weight.max(0.0);
    }
    heights
}

/// Visible value range of a pane's main price data and overlay studies over `first..=last`.
pub(crate) fn visible_price_bounds(
    pane: &PaneModel,
    first: usize,
    last: usize,
) -> Option<(f64, f64)> {
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    let mut any = false;
    for index in first..=last {
        if let Some(sample) = pane.series.sample_at(index)
            && sample.low.is_finite()
            && sample.high.is_finite()
        {
            low = low.min(sample.low);
            high = high.max(sample.high);
            any = true;
        }
        for plot in &pane.studies {
            if plot.visible
                && plot.placement == PlotPlacement::Overlay
                && let Some(value) = plot.value_at(index)
            {
                low = low.min(value);
                high = high.max(value);
                any = true;
            }
        }
    }
    any.then_some((low, high))
}

/// Effective price scale of a pane's main plot: auto scales are fitted to visible data and
/// overlay studies; manual scales are returned unchanged.
pub(crate) fn effective_price_scale(pane: &PaneModel, plot: Rect) -> PriceScale {
    let mut scale = pane.price_scale.clone();
    if !scale.auto {
        return scale;
    }
    let total = pane.series.total_slots();
    let bounds = pane
        .time_scale
        .data_range(plot.w, total)
        .and_then(|(first, last)| visible_price_bounds(pane, first, last))
        .or_else(|| {
            pane.series
                .last_sample()
                .filter(|sample| sample.low.is_finite() && sample.high.is_finite())
                .map(|sample| (sample.low, sample.high))
        });
    if let Some((low, high)) = bounds {
        scale.auto_fit(low, high);
    }
    scale
}

fn sub_plot_scale(pane: &PaneModel, study_id: &str, plot_width: f32) -> PriceScale {
    let mut scale = PriceScale::new();
    let total = pane.series.total_slots();
    let Some((first, last)) = pane.time_scale.data_range(plot_width, total) else {
        return scale;
    };
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    let mut any = false;
    let mut include_zero = false;
    for plot in &pane.studies {
        if !plot.visible || plot.placement != PlotPlacement::OwnPane || plot.study_id != study_id {
            continue;
        }
        if plot.kind == PlotKind::Histogram || plot.kind == PlotKind::Area {
            include_zero = true;
        }
        for index in first..=last {
            if let Some(value) = plot.value_at(index) {
                low = low.min(value);
                high = high.max(value);
                any = true;
            }
        }
    }
    if any {
        if include_zero {
            low = low.min(0.0);
            high = high.max(0.0);
        }
        scale.auto_fit(low, high);
    }
    scale
}

/// Width the price-axis column needs so that price tick labels and the last-price tag fit for
/// the labels produced at `plot_width`. Returns `base_width` unless a pane's formatted labels
/// need more room (normal-priced charts keep the theme/default axis width unchanged).
fn required_axis_width(chart: &Chart, area: Rect, base_width: f32, max_width: f32) -> f32 {
    let plot_width = (area.w - base_width).max(1.0);
    let font_px = if chart.theme.axis_font_px.is_finite() {
        chart.theme.axis_font_px.clamp(6.0, 48.0)
    } else {
        11.0
    };
    let mut widest_chars = 0usize;
    for pane in &chart.panes {
        let probe = Rect::new(area.x, area.y, plot_width, 1.0);
        let scale = effective_price_scale(pane, probe);
        let (lo, hi) = scale.sanitized();
        if !lo.is_finite() || !hi.is_finite() || hi <= lo {
            continue;
        }
        let decimals = decimals_for_range(lo, hi);
        for value in [lo, hi] {
            widest_chars = widest_chars.max(format_price(value, decimals).chars().count());
        }
        if let Some(last) = pane.series.last_sample() {
            widest_chars = widest_chars.max(format_price(last.close, decimals).chars().count());
        }
        for tick in price_ticks(&scale, 0.0, 1.0, MAX_PRICE_TICKS) {
            widest_chars = widest_chars.max(tick.label.chars().count());
        }
    }
    if widest_chars == 0 {
        return base_width;
    }
    let needed =
        (AXIS_LABEL_PADDING + widest_chars as f32 * font_px * AXIS_LABEL_ADVANCE_EM).ceil();
    needed.clamp(base_width, max_width)
}

/// Computes the layout of `chart` for its current area, panes and theme metrics.
///
/// The price-axis column starts at `theme.axis_width` (68 px default) and is widened only when a
/// pane's formatted price labels would not fit (up to 40% of the chart width).
pub fn compute_layout(chart: &Chart) -> ChartLayout {
    let area = sanitize_area(chart.area);
    // Hidden scales reserve no space: the plot expands into the axis column/strip while every
    // transform, drawing and hit-test keeps using the same layout rects.
    let axis_width = if chart.theme.show_price_axis {
        let max_axis_width = (area.w * 0.4).max(0.0);
        let mut width = sanitize_metric(chart.theme.axis_width, 68.0).min(max_axis_width);
        for _ in 0..AXIS_WIDTH_PASSES {
            let needed = required_axis_width(chart, area, width, max_axis_width);
            if needed <= width + 0.01 {
                break;
            }
            width = needed;
        }
        width
    } else {
        0.0
    };
    let plot_width = (area.w - axis_width).max(0.0);
    let time_height = if chart.theme.show_time_axis {
        sanitize_metric(chart.theme.time_axis_height, 24.0).min(area.h)
    } else {
        0.0
    };
    let splitter_height = sanitize_metric(chart.theme.pane_gap, 6.0).min(24.0);
    let plot_height_total = (area.h - time_height).max(0.0);
    let time_axis_x = if chart.price_scale_on_left {
        area.x + axis_width
    } else {
        area.x
    };
    let time_axis = Rect::new(
        time_axis_x,
        area.y + plot_height_total,
        plot_width,
        time_height,
    );
    let count = chart.panes.len();
    if count == 0 {
        return ChartLayout {
            area,
            plots: Vec::new(),
            time_axis,
            splitters: Vec::new(),
        };
    }
    let effective_splitter = if count > 1 { splitter_height } else { 0.0 };
    let content_height = (plot_height_total - effective_splitter * (count - 1) as f32).max(0.0);
    let weights: Vec<f32> = chart.panes.iter().map(|pane| pane.height_weight).collect();
    let heights = distribute_heights(content_height, &weights, MIN_PANE_HEIGHT);
    let mut plots = Vec::with_capacity(count);
    let mut splitters = Vec::with_capacity(count.saturating_sub(1));
    let mut y = area.y;
    for (index, pane) in chart.panes.iter().enumerate() {
        let height = heights.get(index).copied().unwrap_or(0.0);
        let bounds = Rect::new(area.x, y, area.w, height);
        let groups = pane.own_pane_study_ids();
        let main_height = if groups.is_empty() {
            height
        } else if groups.len() == 1 {
            height * 0.65
        } else {
            height * 0.55
        };
        let (main_plot, price_axis) = if chart.price_scale_on_left {
            (
                Rect::new(area.x + axis_width, y, plot_width, main_height),
                Rect::new(area.x, y, axis_width, main_height),
            )
        } else {
            (
                Rect::new(area.x, y, plot_width, main_height),
                Rect::new(area.x + plot_width, y, axis_width, main_height),
            )
        };
        let mut sub_plots = Vec::with_capacity(groups.len());
        if !groups.is_empty() {
            let sub_height = ((height - main_height) / groups.len() as f32).max(0.0);
            for (group_index, study_id) in groups.into_iter().enumerate() {
                let rect = Rect::new(
                    area.x,
                    y + main_height + group_index as f32 * sub_height,
                    plot_width,
                    sub_height,
                );
                let scale = sub_plot_scale(pane, &study_id, plot_width);
                sub_plots.push(StudyPaneLayout {
                    study_id,
                    rect,
                    scale,
                });
            }
        }
        let is_last = index + 1 == count;
        plots.push(PaneLayout {
            pane_index: index,
            pane_id: pane.id,
            bounds,
            main_plot,
            price_axis,
            sub_plots,
            time_axis: is_last.then_some(time_axis),
        });
        if !is_last {
            splitters.push(Rect::new(area.x, bounds.bottom(), area.w, splitter_height));
            y += height + splitter_height;
        }
    }
    ChartLayout {
        area,
        plots,
        time_axis,
        splitters,
    }
}

fn sanitize_area(area: Rect) -> Rect {
    let x = if area.x.is_finite() { area.x } else { 0.0 };
    let y = if area.y.is_finite() { area.y } else { 0.0 };
    let w = if area.w.is_finite() {
        area.w.max(0.0)
    } else {
        0.0
    };
    let h = if area.h.is_finite() {
        area.h.max(0.0)
    } else {
        0.0
    };
    Rect::new(x, y, w, h)
}

fn sanitize_metric(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heights_split_by_weight_and_respect_minimums() {
        let heights = distribute_heights(600.0, &[1.0, 1.0], MIN_PANE_HEIGHT);
        assert!((heights[0] - 300.0).abs() < 1e-4);
        assert!((heights[1] - 300.0).abs() < 1e-4);
        let heights = distribute_heights(600.0, &[3.0, 1.0], MIN_PANE_HEIGHT);
        assert!((heights[0] - 450.0).abs() < 1e-4);
        assert!((heights[1] - 150.0).abs() < 1e-4);
        // The small pane is pinned to the minimum; the rest goes to the large pane.
        let heights = distribute_heights(600.0, &[9.0, 1.0, 1.0], MIN_PANE_HEIGHT);
        assert!((heights[0] - (600.0 - 144.0)).abs() < 1e-3);
        assert!((heights[1] - 72.0).abs() < 1e-4);
        assert!((heights[2] - 72.0).abs() < 1e-4);
        // Too short for every minimum: equal split.
        let heights = distribute_heights(100.0, &[1.0, 3.0], MIN_PANE_HEIGHT);
        assert!((heights[0] - 50.0).abs() < 1e-4);
        assert!((heights[1] - 50.0).abs() < 1e-4);
        // Degenerate weights and heights never panic.
        assert!(
            distribute_heights(0.0, &[1.0], MIN_PANE_HEIGHT)
                .iter()
                .all(|h| *h == 0.0)
        );
        assert!(
            distribute_heights(f32::NAN, &[1.0], MIN_PANE_HEIGHT)
                .iter()
                .all(|h| *h == 0.0)
        );
        assert!(distribute_heights(100.0, &[], MIN_PANE_HEIGHT).is_empty());
        let heights = distribute_heights(300.0, &[f32::NAN, -2.0, 0.0], MIN_PANE_HEIGHT);
        assert!(heights.iter().all(|h| (*h - 100.0).abs() < 1e-3));
    }
}
