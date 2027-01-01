//! Deterministic display-list emission from chart state.
//!
//! [`Chart::build_display_list`] is pure: it reads chart state and emits [`DisplayList`] items in
//! window physical pixels without measuring text. Axis labels and tags use fixed alignments and
//! approximate widths; text is rasterized later by the renderer.

use ochart_core::civil::TimeZone;
use ochart_core::format::{decimals_for_range, format_price};
use ochart_render::{Border, Color, DisplayList, Point, Rect, TextAlign, TextStyle};

use crate::chart::{Chart, CrosshairState, HistoryStart, PendingCreate};
use crate::countdown::format_countdown;
use crate::drawing::{
    Drawing, DrawingId, DrawingStyle, DrawingTool, ELLIPSE_SEGMENTS, FIBONACCI_LEVELS,
    HANDLE_RADIUS, LineStyle, PlotTransform, ellipse_points, fibonacci_level_label,
    fibonacci_level_price, handle_anchor_indices, position_levels, ray_endpoint, text_bounds,
};
use crate::geometry::{GeometryPalette, generate_geometry};
use crate::layout::{
    ChartLayout, PaneLayout, StudyPaneLayout, compute_layout, effective_price_scale,
};
use crate::model::{
    BarData, PaneModel, PlotKind, PlotPlacement, SeriesData, SeriesKind, StudyPlot,
};
use crate::scale::{PriceScale, PriceScaleMode};
use crate::theme::ChartTheme;
use crate::ticks::{TimeTick, max_price_ticks, price_ticks, time_ticks};
use crate::watermark::Watermark;

const AXIS_TAG_HEIGHT: f32 = 18.0;
/// Number of horizontal bands used to paint a gradient plot background.
pub(crate) const GRADIENT_BANDS: usize = 32;
const HANDLE_SIZE: f32 = HANDLE_RADIUS * 2.0;

impl Chart {
    /// Builds the display list for the current chart state in window physical pixels.
    ///
    /// The output is deterministic for identical state: pane backgrounds (solid or gradient
    /// bands), optional watermark behind the grid, grid, series, overlay and own-pane study
    /// plots, last-price line, tag and candle-close countdown, drawings (bodies clipped to the
    /// primary pane's main plot, selection handles on top), crosshair with axis tags, active
    /// tool preview, pane splitters and the active pane outline. Text is never measured here.
    pub fn build_display_list(&self) -> DisplayList {
        build_display_list(self)
    }

    /// Builds the non-crosshair display list (cached by [`Chart::display_list_for_frame`]).
    pub fn build_base_display_list(&self) -> DisplayList {
        build_base_display_list(self)
    }

    /// Builds only the crosshair lines and axis tags for the current hover state.
    ///
    /// Composing [`Chart::build_base_display_list`], this overlay and
    /// [`Chart::build_chrome_display_list`] produces the same chart as
    /// [`Chart::build_display_list`] without rebuilding candles or study plots while hovering.
    pub fn build_crosshair_overlay(&self) -> DisplayList {
        build_crosshair_overlay(self)
    }

    /// Builds the pane splitters and active pane outline drawn above the crosshair.
    pub fn build_chrome_display_list(&self) -> DisplayList {
        build_chrome_display_list(self)
    }
}

pub(crate) fn build_display_list(chart: &Chart) -> DisplayList {
    let mut list = build_base_display_list(chart);
    list.items.extend(build_crosshair_overlay(chart).items);
    list.items.extend(build_chrome_display_list(chart).items);
    list
}

fn build_base_display_list(chart: &Chart) -> DisplayList {
    let mut list = DisplayList::new();
    let theme = &chart.theme;
    let layout = compute_layout(chart);
    if layout.area.is_empty() {
        return list;
    }
    let tz = chart.resolved_timezone();
    list.fill_rect(layout.area, theme.background);
    if !layout.time_axis.is_empty() {
        list.fill_rect(layout.time_axis, theme.axis_background);
    }
    let axis_style = theme.axis_style();
    let label_style = theme.label_style();

    let mut pane_scales: Vec<PriceScale> = Vec::with_capacity(chart.panes.len());
    let mut pane_ticks: Vec<Vec<TimeTick>> = Vec::with_capacity(chart.panes.len());
    for (index, pane) in chart.panes.iter().enumerate() {
        let Some(pane_layout) = layout.plots.get(index) else {
            continue;
        };
        let scale = effective_price_scale(pane, pane_layout.main_plot);
        let ticks = time_ticks(
            &pane.time_scale,
            &pane.series,
            pane_layout.main_plot.x,
            pane_layout.main_plot.w,
            tz,
            12,
        );
        render_pane(
            &mut list,
            index,
            pane,
            pane_layout,
            &scale,
            &ticks,
            theme,
            &axis_style,
            &label_style,
            if index == 0 {
                chart.watermark.as_ref()
            } else {
                None
            },
            chart.countdown,
        );
        pane_scales.push(scale);
        pane_ticks.push(ticks);
    }

    if let Some(marker) = &chart.history_start
        && let (Some(pane), Some(pane_layout)) = (chart.panes.first(), layout.plots.first())
    {
        let scale = pane_scales
            .first()
            .cloned()
            .unwrap_or_else(|| effective_price_scale(pane, pane_layout.main_plot));
        let tf = PlotTransform::new(pane_layout.main_plot, pane.time_scale, scale, &pane.series);
        render_history_start(&mut list, marker, &tf, theme);
    }

    // The shared time axis uses the bottom-most pane that actually has bars, so an empty bottom
    // pane does not blank the axis while upper panes show data.
    let axis_ticks: Vec<TimeTick> = pane_ticks
        .iter()
        .rev()
        .find(|ticks| !ticks.is_empty())
        .cloned()
        .unwrap_or_default();
    render_time_axis(
        &mut list,
        &layout,
        &axis_ticks,
        chart.time_axis_control_rects(),
        theme,
        &axis_style,
    );

    // Drawings and the tool preview belong to the primary pane's main plot. The pending preview
    // is painted on top of existing drawings and handles.
    if let (Some(pane), Some(pane_layout)) = (chart.panes.first(), layout.plots.first()) {
        let scale = pane_scales
            .first()
            .cloned()
            .unwrap_or_else(|| effective_price_scale(pane, pane_layout.main_plot));
        let tf = PlotTransform::new(pane_layout.main_plot, pane.time_scale, scale, &pane.series);
        render_drawings(&mut list, chart, &tf, &chart.panes[0].series, theme);
        if let Some(pending) = &chart.pending {
            render_pending(&mut list, pending, &tf, pane, theme);
        }
    }

    let _ = tz;
    list
}

fn build_chrome_display_list(chart: &Chart) -> DisplayList {
    let mut list = DisplayList::new();
    let theme = &chart.theme;
    let layout = compute_layout(chart);
    for splitter in &layout.splitters {
        render_splitter(&mut list, splitter, theme);
    }
    if let Some(active) = chart.active_pane_index()
        && let Some(pane_layout) = layout.plots.get(active)
    {
        list.rect(
            pane_layout.bounds,
            None,
            Some(Border::new(1.0, theme.selection)),
        );
    }
    list
}

fn snap_half(value: f32) -> f32 {
    if value.is_finite() {
        value.floor() + 0.5
    } else {
        0.5
    }
}

fn last_price_color(bar: BarData, theme: &ChartTheme) -> Color {
    if let Some(color) = theme.price_line_color {
        return color;
    }
    if bar.close > bar.open {
        theme.bullish
    } else if bar.close < bar.open {
        theme.bearish
    } else {
        theme.neutral
    }
}

fn last_price_label_color(bar: BarData, theme: &ChartTheme) -> Color {
    if let Some(fill) = theme.price_line_color {
        return contrast_label_color(fill);
    }
    if bar.close > bar.open {
        theme.bullish_label
    } else if bar.close < bar.open {
        theme.bearish_label
    } else {
        theme.crosshair_label_text
    }
}

/// Readable label color (dark or white) for an arbitrary last-price tag fill.
fn contrast_label_color(fill: Color) -> Color {
    let luminance =
        (0.2126 * f32::from(fill.r) + 0.7152 * f32::from(fill.g) + 0.0722 * f32::from(fill.b))
            / 255.0;
    if luminance > 0.58 {
        Color::rgb(0x0D, 0x11, 0x17)
    } else {
        Color::WHITE
    }
}

fn dash_line(
    list: &mut DisplayList,
    from: Point,
    to: Point,
    color: Color,
    width: f32,
    dash: f32,
    gap: f32,
) {
    if !from.is_finite() || !to.is_finite() {
        return;
    }
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let length = (dx * dx + dy * dy).sqrt();
    if !length.is_finite() || length <= 0.0 {
        return;
    }
    if !dash.is_finite() || dash <= 0.0 || !gap.is_finite() || gap < 0.0 {
        list.line(from, to, color, width);
        return;
    }
    let ux = dx / length;
    let uy = dy / length;
    let period = dash + gap;
    let mut position = 0.0f32;
    let mut guard = 0;
    while position < length && guard < 2048 {
        guard += 1;
        let end = (position + dash).min(length);
        list.line(
            Point::new(from.x + ux * position, from.y + uy * position),
            Point::new(from.x + ux * end, from.y + uy * end),
            color,
            width,
        );
        position += period;
    }
}

#[allow(clippy::too_many_arguments)]
fn push_label(
    list: &mut DisplayList,
    rect: Rect,
    y_top: f32,
    height: f32,
    text: &str,
    style: &TextStyle,
    color: Color,
    align: TextAlign,
) {
    if !rect.is_finite_non_empty() || !y_top.is_finite() || !height.is_finite() || height <= 0.0 {
        return;
    }
    let width = rect.w - 8.0;
    if width <= 0.0 {
        return;
    }
    let y = y_top + ((height - style.size_px * 1.2) * 0.5).max(0.0);
    list.text_with(
        rect.x + 2.0,
        y,
        Some(width),
        text.to_owned(),
        style.clone(),
        color,
        align,
        false,
        true,
    );
}

fn axis_tag_rect(price_axis: Rect, plot: Rect, y: f32) -> Rect {
    let height = AXIS_TAG_HEIGHT
        .min(plot.h.max(0.0))
        .min(price_axis.h.max(0.0));
    if height <= 0.0 || !price_axis.w.is_finite() || price_axis.w <= 0.0 {
        return Rect::new(price_axis.x, plot.y, 0.0, 0.0);
    }
    let top = (y - height * 0.5).clamp(plot.y, (plot.bottom() - height).max(plot.y));
    Rect::new(price_axis.x, top, price_axis.w, height)
}

/// Fills a plot rectangle with the solid `pane_background` or, when the theme defines a
/// gradient, with [`GRADIENT_BANDS`] horizontal bands interpolated top-to-bottom.
fn fill_plot_background(list: &mut DisplayList, rect: Rect, theme: &ChartTheme) {
    if !rect.is_finite_non_empty() {
        return;
    }
    match theme.pane_gradient {
        Some((top, bottom)) => {
            let band_h = rect.h / GRADIENT_BANDS as f32;
            for band in 0..GRADIENT_BANDS {
                let t = band as f32 / (GRADIENT_BANDS - 1) as f32;
                let y = rect.y + band as f32 * band_h;
                let h = if band + 1 == GRADIENT_BANDS {
                    rect.bottom() - y
                } else {
                    band_h
                };
                list.fill_rect(
                    Rect::new(rect.x, y, rect.w, h.max(0.0)),
                    top.lerp(bottom, t),
                );
            }
        }
        None => list.fill_rect(rect, theme.pane_background),
    }
}

/// Draws the sanitized watermark centered in `plot`. The font size is derived from the plot
/// and text length (never measured) so it scales with DPI and pane size.
fn render_watermark(list: &mut DisplayList, watermark: &Watermark, plot: Rect) {
    if !plot.is_finite_non_empty() {
        return;
    }
    let text = watermark.sanitized_text();
    if text.is_empty() {
        return;
    }
    let chars = text.chars().count().max(1) as f32;
    let by_width = plot.w * 0.86 / (chars * 0.62);
    let by_height = plot.h * 0.26;
    let size = by_width.min(by_height).clamp(12.0, 120.0);
    let style = TextStyle::new("Segoe UI", size, 700, false);
    let y = plot.y + (plot.h - size * 1.25) * 0.5;
    list.text_with(
        plot.x,
        y,
        Some(plot.w),
        text,
        style,
        watermark.color,
        TextAlign::Center,
        false,
        false,
    );
}

/// Places the countdown label directly beneath the last-price tag, flipping above the tag and
/// clamping inside the plot when the tag sits near the bottom edge. Returns `None` when the
/// plot is too short to hold tag plus countdown without overlap.
fn countdown_placement(
    tag_rect: Rect,
    plot: Rect,
    theme: &ChartTheme,
    countdown: Option<i64>,
) -> Option<(Rect, String)> {
    let remaining = countdown?;
    if !tag_rect.is_finite_non_empty() || !plot.is_finite_non_empty() {
        return None;
    }
    let height = (theme.axis_font_px * 1.45).clamp(12.0, 28.0);
    if plot.h < tag_rect.h + height + 4.0 {
        return None;
    }
    let mut top = tag_rect.bottom() + 2.0;
    if top + height > plot.bottom() + 0.5 {
        top = tag_rect.y - height - 2.0;
    }
    if top < plot.y - 0.5 || top + height > plot.bottom() + 0.5 {
        return None;
    }
    let rect = Rect::new(tag_rect.x, top, tag_rect.w, height);
    rect.is_finite_non_empty()
        .then(|| (rect, format_countdown(remaining)))
}

#[allow(clippy::too_many_arguments)]
fn render_pane(
    list: &mut DisplayList,
    index: usize,
    pane: &PaneModel,
    pane_layout: &PaneLayout,
    scale: &PriceScale,
    time_tick_list: &[TimeTick],
    theme: &ChartTheme,
    axis_style: &TextStyle,
    label_style: &TextStyle,
    watermark: Option<&Watermark>,
    countdown: Option<i64>,
) {
    let bounds = pane_layout.bounds;
    let plot = pane_layout.main_plot;
    if !bounds.is_finite_non_empty() {
        return;
    }
    if pane_layout.price_axis.is_finite_non_empty() {
        list.fill_rect(
            Rect::new(
                pane_layout.price_axis.x,
                bounds.y,
                pane_layout.price_axis.w,
                bounds.h,
            ),
            theme.axis_background,
        );
    }
    fill_plot_background(list, plot, theme);
    if index == 0
        && let Some(watermark) = watermark
    {
        render_watermark(list, watermark, plot);
    }

    let total = pane.series.total_slots();
    let has_series = !pane.series.is_empty() || pane.series.forming.is_some();
    let has_overlay = pane.studies.iter().any(|plot| {
        plot.visible
            && plot.placement == PlotPlacement::Overlay
            && plot.values.iter().any(|value| value.is_finite())
    });
    let has_data = (has_series && pane.series.visible) || has_overlay;
    let visible = if total == 0 {
        None
    } else {
        pane.time_scale
            .data_range(plot.w, total)
            .map(|(first, last)| {
                (
                    first.saturating_sub(1),
                    last.saturating_add(1).min(total - 1),
                )
            })
    };

    if has_data && plot.is_finite_non_empty() {
        let price_tick_list = price_ticks(scale, plot.y, plot.h, max_price_ticks(plot.h));
        if theme.show_grid {
            // Vertical time grid.
            let minor = theme.grid_minor_color();
            if minor != theme.pane_background {
                for tick in time_tick_list {
                    if tick.x >= plot.x && tick.x <= plot.right() {
                        let x = snap_half(tick.x);
                        list.line(
                            Point::new(x, plot.y),
                            Point::new(x, plot.bottom()),
                            minor,
                            theme.grid_width,
                        );
                    }
                }
            }
            // Horizontal price grid.
            for tick in &price_tick_list {
                if tick.y >= plot.y - 0.5 && tick.y <= plot.bottom() + 0.5 {
                    let y = snap_half(tick.y);
                    list.line(
                        Point::new(plot.x, y),
                        Point::new(plot.right(), y),
                        theme.grid_major_color(),
                        theme.grid_width,
                    );
                }
            }
        }

        let last_bar = pane.series.last_sample().filter(|_| pane.series.visible);
        list.push_clip(plot);
        if pane.series.visible {
            render_series(
                list,
                &pane.series,
                &pane.time_scale,
                plot,
                scale,
                visible,
                theme,
            );
        }
        if let Some((first, last)) = visible {
            for study in &pane.studies {
                if study.visible && study.placement == PlotPlacement::Overlay {
                    draw_plot(
                        list,
                        study,
                        plot,
                        scale,
                        &pane.time_scale,
                        total,
                        first,
                        last,
                        theme,
                    );
                }
            }
        }
        if theme.show_price_line
            && let Some(bar) = last_bar
        {
            let y = scale.price_to_y(bar.close, plot.y, plot.h);
            if y.is_finite() && y >= plot.y - 0.5 && y <= plot.bottom() + 0.5 {
                let y = snap_half(y);
                dash_line(
                    list,
                    Point::new(plot.x, y),
                    Point::new(plot.right(), y),
                    last_price_color(bar, theme),
                    1.0,
                    4.0,
                    3.0,
                );
            }
        }
        list.pop_clip();

        let decimals = decimals_for_range(scale.sanitized().0, scale.sanitized().1);
        let reference_price = pane.series.last_price();
        let tag_position = if theme.show_price_line {
            last_bar.map(|bar| (bar, scale.price_to_y(bar.close, plot.y, plot.h)))
        } else {
            None
        };
        let tag_rect = tag_position
            .filter(|(_, tag_y)| tag_y.is_finite())
            .map(|(_, tag_y)| axis_tag_rect(pane_layout.price_axis, plot, tag_y))
            .filter(|rect| rect.is_finite_non_empty());
        let countdown_plan =
            tag_rect.and_then(|tag| countdown_placement(tag, plot, theme, countdown));
        for tick in &price_tick_list {
            if tick.y < plot.y - 2.0 || tick.y > plot.bottom() + 2.0 || !tick.y.is_finite() {
                continue;
            }
            if let Some((_, tag_y)) = tag_position
                && (tick.y - tag_y).abs() < 13.0
            {
                continue;
            }
            if let Some((rect, _)) = &countdown_plan
                && tick.y + 8.0 > rect.y - 1.0
                && tick.y - 8.0 < rect.bottom() + 1.0
            {
                continue;
            }
            let label = if scale.mode == PriceScaleMode::Regular
                || scale.mode == PriceScaleMode::Logarithmic
            {
                tick.label.clone()
            } else {
                scale.display_label(tick.price, decimals, reference_price)
            };
            push_label(
                list,
                pane_layout.price_axis,
                tick.y - 8.0,
                16.0,
                &label,
                axis_style,
                theme.axis_text_color(),
                TextAlign::Right,
            );
        }
        if let (Some((bar, _)), Some(tag_rect)) = (tag_position, tag_rect) {
            list.rounded_rect(tag_rect, 2.0, Some(last_price_color(bar, theme)), None);
            let label = if scale.mode == PriceScaleMode::Regular
                || scale.mode == PriceScaleMode::Logarithmic
            {
                format_price(bar.close, decimals)
            } else {
                scale.display_label(bar.close, decimals, reference_price)
            };
            push_label(
                list,
                tag_rect,
                tag_rect.y + 1.0,
                (tag_rect.h - 2.0).max(0.0),
                &label,
                axis_style,
                last_price_label_color(bar, theme),
                TextAlign::Right,
            );
        }
        if let Some((rect, text)) = countdown_plan {
            push_label(
                list,
                rect,
                rect.y,
                rect.h,
                &text,
                axis_style,
                theme.axis_text_color(),
                TextAlign::Right,
            );
        }
    }

    // Vertical axis rule between plot and price axis.
    if plot.is_finite_non_empty() {
        let x = if pane_layout.price_axis.x < plot.x {
            snap_half(plot.x + 0.5)
        } else {
            snap_half(plot.right() - 0.5)
        };
        list.line(
            Point::new(x, bounds.y),
            Point::new(x, bounds.bottom()),
            theme.axis_line,
            theme.grid_width,
        );
    }
    render_price_axis_controls(
        list,
        pane_layout.price_axis,
        scale.auto,
        scale.mode == crate::PriceScaleMode::Logarithmic,
        theme,
        axis_style,
    );

    // Own-pane study sub-plots.
    for sub in &pane_layout.sub_plots {
        render_sub_plot(list, pane, pane_layout, sub, axis_style, label_style, theme);
    }

    // Pane separator.
    if bounds.is_finite_non_empty() {
        let y = snap_half(bounds.bottom() - 0.5);
        list.line(
            Point::new(bounds.x, y),
            Point::new(bounds.right(), y),
            theme.axis_line,
            theme.grid_width,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_history_start(
    list: &mut DisplayList,
    marker: &HistoryStart,
    tf: &PlotTransform,
    theme: &ChartTheme,
) {
    let plot = tf.plot;
    if !plot.is_finite_non_empty() || tf.total_bars == 0 {
        return;
    }
    let x = tf.time_to_x(marker.time);
    if !x.is_finite() || x < plot.x - 0.5 || x > plot.right() + 0.5 {
        return;
    }
    let x = snap_half(x.clamp(plot.x, plot.right()));
    dash_line(
        list,
        Point::new(x, plot.y),
        Point::new(x, plot.bottom()),
        theme.alert,
        1.0,
        5.0,
        4.0,
    );
    let label = marker.label.trim();
    if label.is_empty() {
        return;
    }
    let detail = marker
        .detail
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let style = theme.axis_style();
    let line_height = style.size_px + 4.0;
    let text_width = |text: &str| text.chars().count() as f32 * style.size_px * 0.85;
    let widest = std::iter::once(label)
        .chain(detail)
        .map(text_width)
        .fold(0.0f32, f32::max);
    let max_width = (plot.w - 8.0).max(40.0);
    let width = (widest + 14.0).clamp(40.0, max_width);
    let height = if detail.is_some() {
        line_height * 2.0 + 4.0
    } else {
        line_height + 4.0
    };
    let mut tag_x = x + 6.0;
    if tag_x + width > plot.right() - 4.0 {
        tag_x = (x - 6.0 - width).max(plot.x + 4.0);
    }
    let available = (plot.right() - 4.0 - tag_x).max(0.0);
    let tag_rect = Rect::new(tag_x, plot.y + 6.0, width.min(available), height);
    if !tag_rect.is_finite_non_empty() {
        return;
    }
    list.rounded_rect(tag_rect, 3.0, Some(theme.alert), None);
    push_label(
        list,
        tag_rect,
        tag_rect.y + 2.0,
        line_height,
        label,
        &style,
        theme.alert_label,
        TextAlign::Left,
    );
    if let Some(detail) = detail {
        push_label(
            list,
            tag_rect,
            tag_rect.y + 2.0 + line_height,
            line_height,
            detail,
            &style,
            theme.alert_label,
            TextAlign::Left,
        );
    }
}

fn render_sub_plot(
    list: &mut DisplayList,
    pane: &PaneModel,
    pane_layout: &PaneLayout,
    sub: &StudyPaneLayout,
    axis_style: &TextStyle,
    label_style: &TextStyle,
    theme: &ChartTheme,
) {
    let rect = sub.rect;
    if !rect.is_finite_non_empty() {
        return;
    }
    let axis_x = pane_layout.price_axis.x;
    let axis_width = pane_layout.price_axis.w;
    let axis_rect = Rect::new(axis_x, rect.y, axis_width, rect.h);
    if axis_rect.is_finite_non_empty() {
        list.fill_rect(axis_rect, theme.axis_background);
    }
    fill_plot_background(list, rect, theme);
    let total = pane.series.total_slots();
    let ticks = price_ticks(&sub.scale, rect.y, rect.h, max_price_ticks(rect.h).min(4));
    list.push_clip(rect);
    if theme.show_grid {
        for tick in &ticks {
            if tick.y >= rect.y - 0.5 && tick.y <= rect.bottom() + 0.5 {
                let y = snap_half(tick.y);
                list.line(
                    Point::new(rect.x, y),
                    Point::new(rect.right(), y),
                    theme.grid_major_color(),
                    theme.grid_width,
                );
            }
        }
    }
    if let Some((first, last)) = pane
        .time_scale
        .data_range(rect.w, total)
        .map(|(first, last)| {
            (
                first.saturating_sub(1),
                last.saturating_add(1).min(total.max(1) - 1),
            )
        })
    {
        for study in &pane.studies {
            if study.visible
                && study.placement == PlotPlacement::OwnPane
                && study.study_id == sub.study_id
            {
                draw_plot(
                    list,
                    study,
                    rect,
                    &sub.scale,
                    &pane.time_scale,
                    total,
                    first,
                    last,
                    theme,
                );
            }
        }
    }
    list.pop_clip();
    // Study title inside the sub-plot corner.
    let title_rect = Rect::new(rect.x + 6.0, rect.y + 4.0, (rect.w - 12.0).max(0.0), 18.0);
    if title_rect.is_finite_non_empty() {
        list.text_with(
            title_rect.x,
            title_rect.y,
            Some(title_rect.w.min(180.0)),
            sub.study_id.clone(),
            label_style.clone(),
            theme.text_secondary,
            TextAlign::Left,
            false,
            true,
        );
    }
    for tick in &ticks {
        if tick.y < rect.y - 2.0 || tick.y > rect.bottom() + 2.0 {
            continue;
        }
        push_label(
            list,
            axis_rect,
            tick.y - 7.0,
            14.0,
            &tick.label,
            axis_style,
            theme.axis_text_color(),
            TextAlign::Right,
        );
    }
    let x = snap_half(rect.right() - 0.5);
    list.line(
        Point::new(x, rect.y),
        Point::new(x, rect.bottom()),
        theme.axis_line,
        theme.grid_width,
    );
}

/// Draws the unobtrusive `A` (auto-scale) and `L` (logarithmic) badges at the bottom of a
/// pane's price axis. Geometry matches [`Chart::price_axis_control_rects`].
fn render_price_axis_controls(
    list: &mut DisplayList,
    axis: Rect,
    auto: bool,
    log: bool,
    theme: &ChartTheme,
    axis_style: &TextStyle,
) {
    if !axis.is_finite_non_empty() || axis.w < 30.0 || axis.h < 24.0 {
        return;
    }
    let size = (axis.w - 6.0).clamp(12.0, 18.0).min(axis.h - 4.0);
    if size < 12.0 {
        return;
    }
    let right = axis.right() - 3.0;
    let y = axis.bottom() - size - 3.0;
    let l_rect = Rect::new(right - size, y, size, size);
    let a_rect = Rect::new(l_rect.x - 3.0 - size, y, size, size);
    let mut badge_style = axis_style.clone();
    badge_style.size_px = badge_style.size_px.min(size - 2.0);
    badge_style.weight = 600;
    for (rect, label, active) in [(a_rect, "A", auto), (l_rect, "L", log)] {
        let fill = if active {
            theme.selection
        } else {
            theme.axis_background.with_alpha(255)
        };
        list.rounded_rect(rect, 2.0, Some(fill), Some(Border::new(1.0, theme.border)));
        let color = if active {
            contrast_label_color(fill)
        } else {
            theme.axis_text_color()
        };
        let text_y = rect.y + ((size - badge_style.size_px * 1.2) * 0.5).max(0.0);
        list.text_with(
            rect.x,
            text_y,
            Some(rect.w),
            label,
            badge_style.clone(),
            color,
            TextAlign::Center,
            false,
            false,
        );
    }
}

fn render_time_axis(
    list: &mut DisplayList,
    layout: &ChartLayout,
    ticks: &[TimeTick],
    controls: Vec<(Rect, crate::chart::TimeAxisControl)>,
    theme: &ChartTheme,
    axis_style: &TextStyle,
) {
    let axis = layout.time_axis;
    if !axis.is_finite_non_empty() {
        return;
    }
    let top = snap_half(axis.y);
    list.line(
        Point::new(axis.x, top),
        Point::new(axis.right(), top),
        theme.axis_line,
        theme.grid_width,
    );
    let divider = snap_half(axis.right() - 0.5);
    list.line(
        Point::new(divider, axis.y),
        Point::new(divider, axis.bottom()),
        theme.axis_line,
        theme.grid_width,
    );
    for tick in ticks {
        if !tick.x.is_finite() || tick.x < axis.x || tick.x > axis.right() {
            continue;
        }
        let x = snap_half(tick.x);
        list.line(
            Point::new(x, axis.y + 1.0),
            Point::new(x, axis.y + 5.0),
            theme.axis_line,
            theme.grid_width,
        );
        // Labels are centred on the tick; ticks too close to a plot edge keep only their mark
        // so the text never overlaps the neighbouring label or leaves the plot.
        if tick.x < axis.x + 24.0 || tick.x > axis.right() - 24.0 {
            continue;
        }
        let label_width = 120.0f32;
        let left = tick.x - label_width * 0.5;
        let y = axis.y + ((axis.h - axis_style.size_px * 1.2) * 0.5).max(2.0);
        list.text_with(
            left,
            y,
            Some(label_width),
            tick.label.clone(),
            axis_style.clone(),
            theme.axis_text_color(),
            TextAlign::Center,
            false,
            true,
        );
    }
    for (rect, control) in controls {
        if !rect.is_finite_non_empty() {
            continue;
        }
        let label = match control {
            crate::chart::TimeAxisControl::ZoomOut => "-",
            crate::chart::TimeAxisControl::ZoomIn => "+",
            crate::chart::TimeAxisControl::Reset => "Reset",
            crate::chart::TimeAxisControl::ScrollLeft => "<",
            crate::chart::TimeAxisControl::ScrollRight => ">",
        };
        list.rounded_rect(
            rect,
            2.0,
            Some(theme.axis_background.with_alpha(255)),
            Some(Border::new(1.0, theme.border)),
        );
        push_label(
            list,
            rect,
            rect.y + 1.0,
            (rect.h - 2.0).max(0.0),
            label,
            axis_style,
            theme.axis_text_color(),
            TextAlign::Center,
        );
    }
}

fn render_series(
    list: &mut DisplayList,
    series: &SeriesData,
    time: &crate::scale::TimeScale,
    plot: Rect,
    scale: &PriceScale,
    visible: Option<(usize, usize)>,
    theme: &ChartTheme,
) {
    let Some((first, last)) = visible else {
        return;
    };
    let total = series.total_slots();
    if total == 0 {
        return;
    }
    if series.show_volume {
        draw_volume(list, series, time, plot, first, last, theme);
    }
    match series.kind {
        SeriesKind::Candles => draw_candles(list, series, time, plot, scale, first, last, theme),
        SeriesKind::Ohlc => draw_ohlc_bars(list, series, time, plot, scale, first, last, theme),
        SeriesKind::Line => {
            let color = series.color.unwrap_or(theme.series[0]);
            let points = close_points(series, time, plot, scale, first, last);
            if points.len() >= 2 {
                list.polyline(points, color, theme.stroke_width, false);
            } else if let Some(point) = points.first() {
                list.fill_rect(Rect::new(point.x - 1.5, point.y - 1.5, 3.0, 3.0), color);
            }
        }
        SeriesKind::Area => {
            let color = series.color.unwrap_or(theme.series[0]);
            let points = close_points(series, time, plot, scale, first, last);
            if points.len() >= 2 {
                let first_point = points[0];
                let last_point = *points.last().unwrap_or(&first_point);
                let mut polygon = points.clone();
                polygon.push(Point::new(last_point.x, plot.bottom()));
                polygon.push(Point::new(first_point.x, plot.bottom()));
                list.polygon(polygon, Some(color.with_alpha(0x30)), None);
                list.polyline(points, color, theme.stroke_width, false);
            } else if let Some(point) = points.first() {
                list.fill_rect(Rect::new(point.x - 1.5, point.y - 1.5, 3.0, 3.0), color);
            }
        }
    }
}

fn close_points(
    series: &SeriesData,
    time: &crate::scale::TimeScale,
    plot: Rect,
    scale: &PriceScale,
    first: usize,
    last: usize,
) -> Vec<Point> {
    let total = series.total_slots();
    let mut points = Vec::new();
    for index in first..=last.min(total.saturating_sub(1)) {
        let Some(bar) = series.sample_at(index) else {
            continue;
        };
        if !bar.close.is_finite() {
            continue;
        }
        let x = time.index_to_x(index as f32, plot.x, plot.w, total);
        let y = scale.price_to_y(bar.close, plot.y, plot.h);
        if x.is_finite() && y.is_finite() {
            points.push(Point::new(x, y));
        }
    }
    points
}

fn draw_volume(
    list: &mut DisplayList,
    series: &SeriesData,
    time: &crate::scale::TimeScale,
    plot: Rect,
    first: usize,
    last: usize,
    theme: &ChartTheme,
) {
    let volume_height = plot.h * 0.2;
    if !volume_height.is_finite() || volume_height <= 1.0 {
        return;
    }
    let total = series.total_slots();
    let mut max_volume = 0.0f64;
    for index in first..=last.min(total.saturating_sub(1)) {
        if let Some(bar) = series.sample_at(index)
            && bar.volume.is_finite()
        {
            max_volume = max_volume.max(bar.volume);
        }
    }
    if max_volume <= 0.0 {
        return;
    }
    let bar_width = time.safe_bar_width();
    let column_width = (bar_width * 0.7).clamp(1.0, bar_width.max(1.0));
    let base_y = plot.bottom();
    let top_limit = plot.bottom() - volume_height;
    for index in first..=last.min(total.saturating_sub(1)) {
        let Some(bar) = series.sample_at(index) else {
            continue;
        };
        if !bar.volume.is_finite() || bar.volume <= 0.0 {
            continue;
        }
        let x = time.index_to_x(index as f32, plot.x, plot.w, total);
        if !x.is_finite() || x < plot.x - bar_width || x > plot.right() + bar_width {
            continue;
        }
        let raw_height = (bar.volume / max_volume) as f32 * (volume_height - 2.0);
        let height = raw_height.clamp(1.0, volume_height);
        let rect = Rect::new(
            (x - column_width * 0.5).round(),
            (base_y - height).max(top_limit),
            column_width.round().max(1.0),
            height,
        );
        let color = if bar.close >= bar.open {
            theme.volume_up
        } else {
            theme.volume_down
        };
        list.fill_rect(rect, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_candles(
    list: &mut DisplayList,
    series: &SeriesData,
    time: &crate::scale::TimeScale,
    plot: Rect,
    scale: &PriceScale,
    first: usize,
    last: usize,
    theme: &ChartTheme,
) {
    let total = series.total_slots();
    let bar_width = time.safe_bar_width();
    let body_width = (bar_width * 0.7).max(1.0).round();
    let stroke = theme.candle_stroke_width;
    let wick_width = if theme.high_contrast { 2.0 } else { 1.0 };
    for index in first..=last.min(total.saturating_sub(1)) {
        let Some(bar) = series.sample_at(index) else {
            continue;
        };
        if !(bar.high.is_finite()
            && bar.low.is_finite()
            && bar.open.is_finite()
            && bar.close.is_finite())
        {
            continue;
        }
        let x = time.index_to_x(index as f32, plot.x, plot.w, total);
        if !x.is_finite() || x < plot.x - bar_width || x > plot.right() + bar_width {
            continue;
        }
        let y_high = scale.price_to_y(bar.high, plot.y, plot.h);
        let y_low = scale.price_to_y(bar.low, plot.y, plot.h);
        let y_open = scale.price_to_y(bar.open, plot.y, plot.h);
        let y_close = scale.price_to_y(bar.close, plot.y, plot.h);
        if !(y_high.is_finite() && y_low.is_finite() && y_open.is_finite() && y_close.is_finite()) {
            continue;
        }
        let center_x = snap_half(x);
        let parts = theme.candle_parts;
        let is_doji = (bar.close - bar.open).abs() <= f64::EPSILON * bar.close.abs().max(1.0);
        if is_doji {
            // Doji bars are direction-neutral: the neutral wick and body tick follow the
            // combined up/down switch of their part (see CandlePartVisibility).
            if parts.wick_up || parts.wick_down {
                list.line(
                    Point::new(center_x, y_high),
                    Point::new(center_x, y_low),
                    theme.neutral,
                    wick_width,
                );
            }
            if parts.body_up || parts.body_down {
                let half = (body_width * 0.5).max(1.0);
                list.fill_rect(
                    Rect::new(x - half, (y_close - 0.5).floor(), half * 2.0, 1.0),
                    theme.neutral,
                );
            }
            continue;
        }
        let up = bar.close > bar.open;
        let (wick_color, fill_color, border_color) = if up {
            (theme.wick_up, theme.candle_body_up, theme.candle_border_up)
        } else {
            (
                theme.wick_down,
                theme.candle_body_down,
                theme.candle_border_down,
            )
        };
        if parts.wick(up) {
            list.line(
                Point::new(center_x, y_high.floor()),
                Point::new(center_x, y_low.ceil()),
                wick_color,
                wick_width,
            );
        }
        let show_body = parts.body(up);
        let show_border = parts.border(up);
        if !show_body && !show_border {
            continue;
        }
        let top = y_open.min(y_close).round();
        let bottom = y_open.max(y_close).round();
        let height = (bottom - top).max(1.0);
        let body = Rect::new(
            (x - body_width * 0.5).round(),
            top,
            body_width.max(1.0),
            height,
        );
        let border = show_border.then(|| Border::new(stroke, border_color));
        if !show_body {
            // Border-only candle: outline without any body fill.
            list.rect(body, None, border);
            continue;
        }
        // A transparent body fill keeps hollow candles hollow: on a solid background the body
        // is filled with the plot background (covering grid lines exactly like the classic
        // hollow candle), while a gradient background lets the gradient bands show through.
        let fill = if fill_color.a > 0 {
            Some(fill_color)
        } else if theme.pane_gradient.is_some() {
            None
        } else {
            Some(theme.pane_background)
        };
        if fill.is_some() || border.is_some() {
            list.rect(body, fill, border);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ohlc_bars(
    list: &mut DisplayList,
    series: &SeriesData,
    time: &crate::scale::TimeScale,
    plot: Rect,
    scale: &PriceScale,
    first: usize,
    last: usize,
    theme: &ChartTheme,
) {
    let total = series.total_slots();
    let bar_width = time.safe_bar_width();
    let tick_width = (bar_width * 0.3).clamp(1.5, 6.0);
    let stroke = theme.candle_stroke_width;
    for index in first..=last.min(total.saturating_sub(1)) {
        let Some(bar) = series.sample_at(index) else {
            continue;
        };
        if !(bar.high.is_finite()
            && bar.low.is_finite()
            && bar.open.is_finite()
            && bar.close.is_finite())
        {
            continue;
        }
        let x = time.index_to_x(index as f32, plot.x, plot.w, total);
        if !x.is_finite() || x < plot.x - bar_width || x > plot.right() + bar_width {
            continue;
        }
        let y_high = scale.price_to_y(bar.high, plot.y, plot.h);
        let y_low = scale.price_to_y(bar.low, plot.y, plot.h);
        let y_open = scale.price_to_y(bar.open, plot.y, plot.h);
        let y_close = scale.price_to_y(bar.close, plot.y, plot.h);
        if !(y_high.is_finite() && y_low.is_finite() && y_open.is_finite() && y_close.is_finite()) {
            continue;
        }
        let color = if bar.close > bar.open {
            theme.candle_border_up
        } else if bar.close < bar.open {
            theme.candle_border_down
        } else {
            theme.neutral
        };
        let center_x = snap_half(x);
        list.line(
            Point::new(center_x, y_high),
            Point::new(center_x, y_low),
            color,
            stroke,
        );
        let y_open_line = snap_half(y_open);
        let y_close_line = snap_half(y_close);
        list.line(
            Point::new(x - tick_width, y_open_line),
            Point::new(x, y_open_line),
            color,
            stroke,
        );
        list.line(
            Point::new(x, y_close_line),
            Point::new(x + tick_width, y_close_line),
            color,
            stroke,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_plot(
    list: &mut DisplayList,
    plot: &StudyPlot,
    rect: Rect,
    scale: &PriceScale,
    time: &crate::scale::TimeScale,
    total_bars: usize,
    first: usize,
    last: usize,
    theme: &ChartTheme,
) {
    if !plot.visible || !rect.is_finite_non_empty() || plot.values.is_empty() {
        return;
    }
    let last = last.min(plot.values.len() - 1);
    if first > last {
        return;
    }
    let width = theme.stroke_width;
    let bar_width = time.safe_bar_width();
    match plot.kind {
        PlotKind::Line => {
            for segment in plot_segments(plot, time, rect, scale, total_bars, first, last) {
                if segment.len() >= 2 {
                    list.polyline(segment, plot.color, width, false);
                } else if let Some(point) = segment.first() {
                    list.fill_rect(
                        Rect::new(point.x - 1.5, point.y - 1.5, 3.0, 3.0),
                        plot.color,
                    );
                }
            }
        }
        PlotKind::Dots => {
            for index in first..=last {
                let Some(value) = plot.value_at(index) else {
                    continue;
                };
                let x = time.index_to_x(index as f32, rect.x, rect.w, total_bars);
                let y = scale.price_to_y(value, rect.y, rect.h);
                if x.is_finite() && y.is_finite() {
                    list.fill_rect(Rect::new(x - 1.5, y - 1.5, 3.0, 3.0), plot.color);
                }
            }
        }
        PlotKind::Histogram => {
            let zero_y = scale.price_to_y(0.0, rect.y, rect.h);
            if !zero_y.is_finite() {
                return;
            }
            let column_width = (bar_width * 0.7)
                .clamp(1.0, bar_width.max(1.0))
                .round()
                .max(1.0);
            for index in first..=last {
                let Some(value) = plot.value_at(index) else {
                    continue;
                };
                let x = time.index_to_x(index as f32, rect.x, rect.w, total_bars);
                let y = scale.price_to_y(value, rect.y, rect.h);
                if !x.is_finite()
                    || !y.is_finite()
                    || x < rect.x - bar_width
                    || x > rect.right() + bar_width
                {
                    continue;
                }
                let top = y.min(zero_y);
                let height = (y - zero_y).abs().max(1.0);
                list.fill_rect(
                    Rect::new((x - column_width * 0.5).round(), top, column_width, height),
                    plot.color,
                );
            }
        }
        PlotKind::Area => {
            let base_y = if plot.placement == PlotPlacement::Overlay {
                rect.bottom()
            } else {
                scale
                    .price_to_y(0.0, rect.y, rect.h)
                    .clamp(rect.y, rect.bottom())
            };
            for segment in plot_segments(plot, time, rect, scale, total_bars, first, last) {
                if segment.len() >= 2 {
                    let first_point = segment[0];
                    let last_point = *segment.last().unwrap_or(&first_point);
                    let mut polygon = segment.clone();
                    polygon.push(Point::new(last_point.x, base_y));
                    polygon.push(Point::new(first_point.x, base_y));
                    list.polygon(polygon, Some(plot.color.with_alpha(0x30)), None);
                    list.polyline(segment, plot.color, width, false);
                } else if let Some(point) = segment.first() {
                    list.fill_rect(
                        Rect::new(point.x - 1.5, point.y - 1.5, 3.0, 3.0),
                        plot.color,
                    );
                }
            }
        }
    }
}

fn plot_segments(
    plot: &StudyPlot,
    time: &crate::scale::TimeScale,
    rect: Rect,
    scale: &PriceScale,
    total_bars: usize,
    first: usize,
    last: usize,
) -> Vec<Vec<Point>> {
    let mut segments: Vec<Vec<Point>> = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    for index in first..=last {
        match plot.value_at(index) {
            Some(value) => {
                let x = time.index_to_x(index as f32, rect.x, rect.w, total_bars);
                let y = scale.price_to_y(value, rect.y, rect.h);
                if x.is_finite() && y.is_finite() {
                    current.push(Point::new(x, y));
                } else if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
            }
            None => {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
            }
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    segments
}

fn rect_from_points(a: Point, b: Point) -> Rect {
    Rect::new(
        a.x.min(b.x),
        a.y.min(b.y),
        (a.x - b.x).abs(),
        (a.y - b.y).abs(),
    )
}

/// Dash length in pixels for [`LineStyle::Dashed`] strokes.
const DASH_LENGTH: f32 = 8.0;
/// Gap length in pixels between dashes for [`LineStyle::Dashed`] strokes.
const DASH_GAP: f32 = 5.0;
/// Dot length in pixels for [`LineStyle::Dotted`] strokes.
const DOT_LENGTH: f32 = 2.0;
/// Gap length in pixels between dots for [`LineStyle::Dotted`] strokes.
const DOT_GAP: f32 = 4.0;

/// Draws a straight segment with the drawing's line style (solid, dashed or dotted).
fn draw_styled_segment(
    list: &mut DisplayList,
    from: Point,
    to: Point,
    color: Color,
    width: f32,
    style: LineStyle,
) {
    if style == LineStyle::Solid {
        list.line(from, to, color, width);
        return;
    }
    if !from.is_finite() || !to.is_finite() {
        return;
    }
    let (dash, gap) = match style {
        LineStyle::Solid => (0.0, 0.0),
        LineStyle::Dashed => (DASH_LENGTH, DASH_GAP),
        LineStyle::Dotted => (DOT_LENGTH, DOT_GAP),
    };
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let length = (dx * dx + dy * dy).sqrt();
    if !length.is_finite() || length <= 0.0 {
        return;
    }
    let ux = dx / length;
    let uy = dy / length;
    let period = dash + gap;
    let mut position = 0.0f32;
    let mut guard = 0usize;
    while position < length && guard < 4096 {
        guard += 1;
        let end = (position + dash).min(length);
        list.line(
            Point::new(from.x + ux * position, from.y + uy * position),
            Point::new(from.x + ux * end, from.y + uy * end),
            color,
            width,
        );
        position += period;
    }
}

/// Draws a polyline with the drawing's line style (closed optionally).
fn draw_styled_polyline(
    list: &mut DisplayList,
    points: &[Point],
    color: Color,
    width: f32,
    style: LineStyle,
    closed: bool,
) {
    if points.len() < 2 {
        return;
    }
    if style == LineStyle::Solid {
        list.polyline(points.to_vec(), color, width, closed);
        return;
    }
    for segment in points.windows(2) {
        draw_styled_segment(list, segment[0], segment[1], color, width, style);
    }
    if closed && let (Some(first), Some(last)) = (points.first(), points.last()) {
        draw_styled_segment(list, *last, *first, color, width, style);
    }
}

/// Draws a rectangle outline with the drawing's line style; solid rectangles keep the single
/// border item so existing solid drawings and goldens stay byte-identical.
fn draw_styled_rect_outline(
    list: &mut DisplayList,
    rect: Rect,
    color: Color,
    width: f32,
    style: LineStyle,
) {
    if style == LineStyle::Solid {
        list.rect(rect, None, Some(Border::new(width.max(1.0), color)));
        return;
    }
    let top_left = Point::new(rect.x, rect.y);
    let top_right = Point::new(rect.right(), rect.y);
    let bottom_right = Point::new(rect.right(), rect.bottom());
    let bottom_left = Point::new(rect.x, rect.bottom());
    draw_styled_segment(list, top_left, top_right, color, width, style);
    draw_styled_segment(list, top_right, bottom_right, color, width, style);
    draw_styled_segment(list, bottom_right, bottom_left, color, width, style);
    draw_styled_segment(list, bottom_left, top_left, color, width, style);
}

fn render_drawings(
    list: &mut DisplayList,
    chart: &Chart,
    tf: &PlotTransform,
    series: &crate::model::SeriesData,
    theme: &ChartTheme,
) {
    let plot = tf.plot;
    if !plot.is_finite_non_empty() {
        return;
    }
    list.push_clip(plot);
    for drawing in &chart.drawings {
        if drawing.visible {
            render_drawing_body(
                list,
                drawing,
                chart.selection == Some(drawing.id),
                tf,
                plot,
                Some(series),
                theme,
            );
        }
    }
    list.pop_clip();
    if let Some(selected) = chart.selection.and_then(|id| chart.drawing(id))
        && selected.visible
        && !selected.locked
    {
        let opacity = selected.style.stroke_alpha;
        let handle_fill = theme
            .handle_fill
            .with_alpha(DrawingStyle::scale_alpha(theme.handle_fill.a, opacity));
        let handle_border = theme
            .selection
            .with_alpha(DrawingStyle::scale_alpha(theme.selection.a, opacity));
        for index in handle_anchor_indices(selected) {
            let point = tf.anchor_to_point(&selected.anchors[index]);
            if point.x >= plot.x - 8.0
                && point.x <= plot.right() + 8.0
                && point.y >= plot.y - 8.0
                && point.y <= plot.bottom() + 8.0
            {
                let handle = Rect::new(
                    (point.x - HANDLE_RADIUS).round(),
                    (point.y - HANDLE_RADIUS).round(),
                    HANDLE_SIZE,
                    HANDLE_SIZE,
                );
                list.rect(
                    handle,
                    Some(handle_fill),
                    Some(Border::new(1.5, handle_border)),
                );
            }
        }
    }
}

fn render_drawing_body(
    list: &mut DisplayList,
    drawing: &Drawing,
    selected: bool,
    tf: &PlotTransform,
    plot: Rect,
    series: Option<&crate::model::SeriesData>,
    theme: &ChartTheme,
) {
    let points: Vec<Point> = drawing
        .anchors
        .iter()
        .map(|anchor| tf.anchor_to_point(anchor))
        .collect();
    if points.is_empty() || points.iter().any(|point| !point.is_finite()) {
        return;
    }
    let base_color = drawing.style.color.unwrap_or(theme.drawing);
    let width = drawing
        .style
        .stroke_width()
        .max(if theme.high_contrast { 2.0 } else { 0.0 });
    let style = &drawing.style;
    let line_style = style.line_style;
    let selection_color = style.apply_opacity(theme.selection);
    let main_color = if selected {
        selection_color
    } else {
        style.apply_opacity(base_color)
    };
    match drawing.tool {
        DrawingTool::Select => {}
        DrawingTool::Trendline => {
            if points.len() >= 2 {
                draw_styled_segment(list, points[0], points[1], main_color, width, line_style);
            }
        }
        DrawingTool::Ray => {
            if points.len() >= 2 {
                let far = ray_endpoint(points[0], points[1], plot);
                draw_styled_segment(list, points[0], far, main_color, width, line_style);
            }
        }
        DrawingTool::HorizontalLine => {
            let y = snap_half(points[0].y);
            draw_styled_segment(
                list,
                Point::new(plot.x, y),
                Point::new(plot.right(), y),
                main_color,
                width,
                line_style,
            );
        }
        DrawingTool::VerticalLine => {
            let x = snap_half(points[0].x);
            draw_styled_segment(
                list,
                Point::new(x, plot.y),
                Point::new(x, plot.bottom()),
                main_color,
                width,
                line_style,
            );
        }
        DrawingTool::Rectangle => {
            if points.len() < 2 {
                return;
            }
            let rect = rect_from_points(points[0], points[1]);
            if rect.is_finite_non_empty() {
                let fill = style.fill_color(base_color);
                if line_style == LineStyle::Solid {
                    list.rect(
                        rect,
                        Some(fill),
                        Some(Border::new(width.max(1.0), main_color)),
                    );
                } else {
                    list.rect(rect, Some(fill), None);
                    draw_styled_rect_outline(list, rect, main_color, width, line_style);
                }
            }
        }
        DrawingTool::Circle => {
            if points.len() < 2 {
                return;
            }
            let rect = rect_from_points(points[0], points[1]);
            let outline = ellipse_points(points[0], points[1], ELLIPSE_SEGMENTS);
            if rect.is_finite_non_empty() && outline.len() >= 3 {
                list.polygon(outline.clone(), Some(style.fill_color(base_color)), None);
                draw_styled_polyline(list, &outline, main_color, width, line_style, true);
            }
        }
        DrawingTool::Path | DrawingTool::Brush => {
            draw_styled_polyline(list, &points, main_color, width, line_style, false);
        }
        DrawingTool::LongPosition | DrawingTool::ShortPosition => {
            if points.len() < 2 {
                return;
            }
            render_position_body(
                list, drawing, points[0], points[1], main_color, tf, plot, theme,
            );
        }
        DrawingTool::Fibonacci => {
            if points.len() < 2 {
                return;
            }
            let rect = rect_from_points(points[0], points[1]);
            if rect.is_finite_non_empty() {
                list.fill_rect(
                    rect,
                    style.apply_opacity(base_color.with_alpha(style.fill_alpha.min(24))),
                );
            }
            let x_left = rect.x;
            let x_right = rect.right().max(rect.x + 1.0);
            let decimals = tf.price.decimals_hint();
            let label_style = theme.axis_style();
            for &level in &FIBONACCI_LEVELS {
                let Some(price) = fibonacci_level_price(drawing, level) else {
                    continue;
                };
                let y = snap_half(tf.price_to_y(price));
                if !y.is_finite() {
                    continue;
                }
                let line_width = if (level - 0.5).abs() < 1e-9 {
                    width.max(1.5)
                } else {
                    (width * 0.75).max(1.0)
                };
                draw_styled_segment(
                    list,
                    Point::new(x_left, y),
                    Point::new(x_right, y),
                    main_color,
                    line_width,
                    line_style,
                );
                if style.show_labels {
                    let label = format!(
                        "{} {}",
                        fibonacci_level_label(level),
                        format_price(price, decimals)
                    );
                    let text_width = 140.0f32;
                    let text_x = (x_right - text_width - 4.0).max(plot.x + 2.0);
                    list.text_with(
                        text_x,
                        y - 15.0,
                        Some(text_width),
                        label,
                        label_style.clone(),
                        main_color,
                        TextAlign::Right,
                        false,
                        true,
                    );
                }
            }
            if selected && rect.is_finite_non_empty() {
                if line_style == LineStyle::Solid {
                    list.rect(rect, None, Some(Border::new(1.0, selection_color)));
                } else {
                    draw_styled_rect_outline(list, rect, selection_color, 1.0, line_style);
                }
            }
        }
        DrawingTool::Text => {
            let bounds =
                text_bounds(drawing, tf).unwrap_or(Rect::new(points[0].x, points[0].y, 80.0, 20.0));
            if selected {
                if line_style == LineStyle::Solid {
                    list.rect(bounds, None, Some(Border::new(1.0, selection_color)));
                } else {
                    draw_styled_rect_outline(list, bounds, selection_color, 1.0, line_style);
                }
            }
            let font = theme.text_style(style.font_size_px);
            let color = style.apply_opacity(style.color.unwrap_or(theme.text));
            let (text, text_color) = match drawing.text.as_deref() {
                Some(value) if !value.is_empty() => (value.to_owned(), color),
                _ => (
                    String::from("(text)"),
                    style.apply_opacity(theme.text_muted),
                ),
            };
            list.text_with(
                bounds.x + 4.0,
                bounds.y + 3.0,
                Some((bounds.w - 8.0).max(1.0)),
                text,
                font,
                text_color,
                TextAlign::Left,
                true,
                false,
            );
        }
        DrawingTool::Measure => {
            if points.len() < 2 {
                return;
            }
            let a = points[0];
            let b = points[1];
            let rect = rect_from_points(a, b);
            if rect.is_finite_non_empty() {
                list.fill_rect(rect, style.apply_opacity(theme.measure_fill));
                if line_style == LineStyle::Solid {
                    list.rect(rect, None, Some(Border::new(1.0, main_color)));
                } else {
                    draw_styled_rect_outline(list, rect, main_color, 1.0, line_style);
                }
            }
            let y1 = snap_half(a.y);
            let y2 = snap_half(b.y);
            draw_styled_segment(
                list,
                Point::new(rect.x, y1),
                Point::new(rect.right(), y1),
                main_color,
                1.0,
                line_style,
            );
            draw_styled_segment(
                list,
                Point::new(rect.x, y2),
                Point::new(rect.right(), y2),
                main_color,
                1.0,
                line_style,
            );
            if style.show_labels
                && let Some(stats) = tf.measure_stats(drawing)
            {
                let decimals = tf.price.decimals_hint();
                let delta_text = if stats.price_delta >= 0.0 {
                    format!("+{}", format_price(stats.price_delta, decimals))
                } else {
                    format_price(stats.price_delta, decimals)
                };
                let percent_text = format!("{:+.2}%", stats.percent);
                let first_line = format!("{delta_text} ({percent_text})");
                let second_line = format!(
                    "{} bars · {}",
                    stats.bars,
                    format_duration(stats.duration_ms)
                );
                let direction_color = style.apply_opacity(if stats.rising {
                    theme.bullish
                } else {
                    theme.bearish
                });
                let font = theme.text_style(style.font_size_px);
                let box_width = 208.0f32.min(plot.w.max(0.0));
                let box_height = font.size_px * 2.5 + 8.0;
                let top = if rect.y - box_height - 8.0 >= plot.y {
                    rect.y - box_height - 8.0
                } else {
                    (rect.y + 6.0)
                        .min((plot.bottom() - box_height - 2.0).max(plot.y + 2.0))
                        .max(plot.y + 2.0)
                };
                let left = rect
                    .x
                    .min((plot.right() - box_width - 2.0).max(plot.x + 2.0))
                    .max(plot.x + 2.0);
                let label_rect = Rect::new(left, top, box_width, box_height);
                if label_rect.is_finite_non_empty() {
                    list.rounded_rect(
                        label_rect,
                        3.0,
                        Some(style.apply_opacity(theme.axis_background.with_alpha(230))),
                        Some(Border::new(1.0, main_color)),
                    );
                    let text_width = Some((box_width - 12.0).max(1.0));
                    list.text_with(
                        left + 6.0,
                        top + 3.0,
                        text_width,
                        first_line,
                        font.clone(),
                        direction_color,
                        TextAlign::Left,
                        false,
                        true,
                    );
                    list.text_with(
                        left + 6.0,
                        top + 5.0 + font.size_px * 1.25,
                        text_width,
                        second_line,
                        theme.axis_style(),
                        style.apply_opacity(theme.text_secondary),
                        TextAlign::Left,
                        false,
                        true,
                    );
                }
            }
        }
        _ => {
            let palette = GeometryPalette::from_drawing(drawing, tf, theme, selected);
            for primitive in generate_geometry(drawing, tf, series, &palette) {
                primitive.emit(list);
            }
        }
    }
}

/// Renders the reward/risk zones, entry/target/stop lines, zone labels and measure-style stats
/// box of a Long position or Short position drawing.
#[allow(clippy::too_many_arguments)]
fn render_position_body(
    list: &mut DisplayList,
    drawing: &Drawing,
    entry_point: Point,
    clicked_point: Point,
    main_color: Color,
    tf: &PlotTransform,
    plot: Rect,
    theme: &ChartTheme,
) {
    let Some(levels) = position_levels(drawing) else {
        return;
    };
    let style = &drawing.style;
    let line_style = style.line_style;
    let entry_y = tf.price_to_y(levels.entry);
    let target_y = tf.price_to_y(levels.target);
    let stop_y = tf.price_to_y(levels.stop);
    if !entry_y.is_finite() || !target_y.is_finite() || !stop_y.is_finite() {
        return;
    }
    let left = entry_point.x.min(clicked_point.x);
    let right = entry_point.x.max(clicked_point.x);
    let width_px = (right - left).max(1.0);
    let reward_top = entry_y.min(target_y);
    let reward_bottom = entry_y.max(target_y);
    let risk_top = entry_y.min(stop_y);
    let risk_bottom = entry_y.max(stop_y);
    let reward_rect = Rect::new(
        left,
        reward_top,
        width_px,
        (reward_bottom - reward_top).max(0.0),
    );
    let risk_rect = Rect::new(left, risk_top, width_px, (risk_bottom - risk_top).max(0.0));
    let reward_color = style.apply_opacity(theme.bullish.with_alpha(style.fill_alpha));
    let risk_color = style.apply_opacity(theme.bearish.with_alpha(style.fill_alpha));
    if reward_rect.is_finite_non_empty() {
        list.fill_rect(reward_rect, reward_color);
    }
    if risk_rect.is_finite_non_empty() {
        list.fill_rect(risk_rect, risk_color);
    }
    let outer_left = left;
    let outer_top = reward_top.min(risk_top);
    let outer_bottom = reward_bottom.max(risk_bottom);
    let outer = Rect::new(
        outer_left,
        outer_top,
        width_px,
        (outer_bottom - outer_top).max(0.0),
    );
    draw_styled_rect_outline(list, outer, main_color, 1.0, line_style);
    for y in [entry_y, target_y, stop_y] {
        let y = snap_half(y);
        draw_styled_segment(
            list,
            Point::new(outer_left, y),
            Point::new(outer_left + width_px, y),
            main_color,
            1.0,
            line_style,
        );
    }
    if !style.show_labels {
        return;
    }
    let decimals = tf.price.decimals_hint();
    let percent_of = |value: f64| {
        if levels.entry != 0.0 {
            value / levels.entry.abs() * 100.0
        } else {
            0.0
        }
    };
    let font = theme.text_style(style.font_size_px);
    let text_width = Some((width_px - 12.0).max(1.0));
    let reward_label = format!(
        "REWARD +{} (+{:.2}%)",
        format_price(levels.reward, decimals),
        percent_of(levels.reward)
    );
    let risk_label = format!(
        "RISK -{} (-{:.2}%)",
        format_price(levels.risk, decimals),
        percent_of(levels.risk)
    );
    if reward_bottom - reward_top >= font.size_px {
        list.text_with(
            outer_left + 6.0,
            reward_top + 3.0,
            text_width,
            reward_label,
            font.clone(),
            style.apply_opacity(theme.bullish),
            TextAlign::Left,
            false,
            true,
        );
    }
    if risk_bottom - risk_top >= font.size_px {
        list.text_with(
            outer_left + 6.0,
            risk_top + 3.0,
            text_width,
            risk_label,
            font.clone(),
            style.apply_opacity(theme.bearish),
            TextAlign::Left,
            false,
            true,
        );
    }
    // Measure-style stats box (price delta/percent and bars/duration between entry and the
    // second anchor's time) placed above or inside the box like the Measure tool.
    if let Some(stats) = tf.measure_stats(drawing) {
        let delta_text = if stats.price_delta >= 0.0 {
            format!("+{}", format_price(stats.price_delta, decimals))
        } else {
            format_price(stats.price_delta, decimals)
        };
        let first_line = format!(
            "{} {} ({:+.2}%)",
            if levels.long { "LONG" } else { "SHORT" },
            delta_text,
            stats.percent
        );
        let second_line = format!(
            "{} bars · {} · entry {}",
            stats.bars,
            format_duration(stats.duration_ms),
            format_price(levels.entry, decimals)
        );
        let box_width = 248.0f32.min(plot.w.max(0.0));
        let box_height = font.size_px * 2.5 + 8.0;
        let top = if outer.y - box_height - 8.0 >= plot.y {
            outer.y - box_height - 8.0
        } else {
            (outer.y + 6.0)
                .min((plot.bottom() - box_height - 2.0).max(plot.y + 2.0))
                .max(plot.y + 2.0)
        };
        let label_left = outer
            .x
            .min((plot.right() - box_width - 2.0).max(plot.x + 2.0))
            .max(plot.x + 2.0);
        let label_rect = Rect::new(label_left, top, box_width, box_height);
        if label_rect.is_finite_non_empty() {
            list.rounded_rect(
                label_rect,
                3.0,
                Some(style.apply_opacity(theme.axis_background.with_alpha(230))),
                Some(Border::new(1.0, main_color)),
            );
            let width_limit = Some((box_width - 12.0).max(1.0));
            list.text_with(
                label_left + 6.0,
                top + 3.0,
                width_limit,
                first_line,
                font.clone(),
                style.apply_opacity(if levels.long {
                    theme.bullish
                } else {
                    theme.bearish
                }),
                TextAlign::Left,
                false,
                true,
            );
            list.text_with(
                label_left + 6.0,
                top + 5.0 + font.size_px * 1.25,
                width_limit,
                second_line,
                theme.axis_style(),
                style.apply_opacity(theme.text_secondary),
                TextAlign::Left,
                false,
                true,
            );
        }
    }
}

fn format_duration(ms: i64) -> String {
    let negative = ms < 0;
    let total = ms.unsigned_abs();
    let seconds = total / 1000;
    let minutes = seconds / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    let text = if days > 0 {
        format!("{}d {}h", days, hours % 24)
    } else if hours > 0 {
        format!("{}h {}m", hours, minutes % 60)
    } else if minutes > 0 {
        format!("{}m", minutes)
    } else {
        format!("{}s", seconds)
    };
    if negative { format!("-{text}") } else { text }
}

fn render_pending(
    list: &mut DisplayList,
    pending: &PendingCreate,
    tf: &PlotTransform,
    pane: &PaneModel,
    theme: &ChartTheme,
) {
    let plot = tf.plot;
    if !plot.is_finite_non_empty() {
        return;
    }
    let start = tf.anchor_to_point(&pending.start);
    let end = tf.anchor_to_point(&pending.current);
    if !start.is_finite() || !end.is_finite() {
        return;
    }
    let color = theme.selection;
    list.push_clip(plot);
    match pending.tool {
        DrawingTool::Trendline => list.line(start, end, color, 1.5),
        DrawingTool::Ray => {
            let far = ray_endpoint(start, end, plot);
            list.line(start, far, color, 1.5);
        }
        DrawingTool::Rectangle => {
            let rect = rect_from_points(start, end);
            if rect.is_finite_non_empty() {
                list.rect(
                    rect,
                    Some(color.with_alpha(30)),
                    Some(Border::new(1.0, color)),
                );
            }
        }
        DrawingTool::Fibonacci => {
            let rect = rect_from_points(start, end);
            if rect.is_finite_non_empty() {
                list.rect(
                    rect,
                    Some(color.with_alpha(18)),
                    Some(Border::new(1.0, color)),
                );
            }
            let mid_y = (start.y + end.y) * 0.5;
            let x_left = start.x.min(end.x);
            let x_right = start.x.max(end.x).max(x_left + 1.0);
            for y in [snap_half(start.y), snap_half(mid_y), snap_half(end.y)] {
                list.line(Point::new(x_left, y), Point::new(x_right, y), color, 1.0);
            }
        }
        DrawingTool::Measure => {
            let rect = rect_from_points(start, end);
            if rect.is_finite_non_empty() {
                list.rect(
                    rect,
                    Some(theme.measure_fill),
                    Some(Border::new(1.0, color)),
                );
            }
            list.line(start, end, color, 1.0);
        }
        DrawingTool::Circle => {
            let outline = ellipse_points(start, end, ELLIPSE_SEGMENTS);
            if outline.len() >= 3 {
                list.polygon(outline.clone(), Some(color.with_alpha(30)), None);
                list.polyline(outline, color, 1.5, true);
            }
        }
        DrawingTool::Path | DrawingTool::Brush => {
            let mut points: Vec<Point> = pending
                .points
                .iter()
                .map(|anchor| tf.anchor_to_point(anchor))
                .filter(|point| point.is_finite())
                .collect();
            if points.is_empty() {
                points.push(start);
            }
            let last = *points.last().unwrap_or(&start);
            if (last.x - end.x).abs() > 0.1 || (last.y - end.y).abs() > 0.1 {
                points.push(end);
            }
            if points.len() >= 2 {
                list.polyline(points, color, 1.5, false);
            } else {
                list.line(start, end, color, 1.5);
            }
        }
        DrawingTool::LongPosition | DrawingTool::ShortPosition => {
            let temp = Drawing::new(
                DrawingId::new(0),
                pending.tool,
                vec![pending.start, pending.current],
            )
            .with_style(
                DrawingStyle::new()
                    .with_color(color)
                    .with_fill_alpha(30)
                    .with_show_labels(false),
            );
            render_position_body(list, &temp, start, end, color, tf, plot, theme);
        }
        _ => {
            if let crate::PlacementMode::Sequential(count) = pending.tool.spec().placement
                && pending.points.len() < count
            {
                // Live preview on intermediate sequential clicks: draw the anchors placed so far
                // plus a segment to the cursor until the final click creates the full geometry.
                let mut progress: Vec<Point> = pending
                    .points
                    .iter()
                    .map(|anchor| tf.anchor_to_point(anchor))
                    .filter(|point| point.is_finite())
                    .collect();
                progress.push(end);
                if progress.len() >= 2 {
                    list.polyline(progress, color, 1.5, false);
                }
            } else {
                let mut anchors = if pending.points.len() >= 2 {
                    pending.points.clone()
                } else {
                    vec![pending.start, pending.current]
                };
                if anchors.len() < pending.tool.anchor_count() {
                    let _ = pane;
                } else {
                    let preview = Drawing::new(
                        DrawingId::new(0),
                        pending.tool,
                        std::mem::take(&mut anchors),
                    )
                    .with_style(
                        DrawingStyle::new()
                            .with_color(color)
                            .with_fill_alpha(30)
                            .with_show_labels(false),
                    );
                    let palette = GeometryPalette::from_drawing(&preview, tf, theme, false);
                    for primitive in generate_geometry(&preview, tf, Some(&pane.series), &palette) {
                        primitive.emit(list);
                    }
                }
            }
        }
    }
    list.pop_clip();
}

#[allow(clippy::too_many_arguments)]
fn render_crosshair(
    list: &mut DisplayList,
    crosshair: &CrosshairState,
    pane: &PaneModel,
    pane_layout: &PaneLayout,
    scale: &PriceScale,
    layout: &ChartLayout,
    tz: &TimeZone,
    theme: &ChartTheme,
    axis_style: &TextStyle,
) {
    let plot = pane_layout.main_plot;
    if !plot.is_finite_non_empty() {
        return;
    }
    let total = pane.series.total_slots();
    // The vertical line sits on the snapped bar-slot centre (including extrapolated empty slots
    // to the right of the last candle); a series with no slots falls back to the raw cursor x.
    let raw_x = match crosshair.bar_index {
        Some(index) => pane
            .time_scale
            .index_to_x(index as f32, plot.x, plot.w, total),
        None => crosshair.x,
    };
    let raw_y = scale.price_to_y(crosshair.price, plot.y, plot.h);
    if !raw_x.is_finite() || !raw_y.is_finite() {
        return;
    }
    let x = raw_x.clamp(plot.x, plot.right());
    let y = raw_y.clamp(plot.y, plot.bottom());
    let line_x = snap_half(x);
    let line_y = snap_half(y);
    dash_line(
        list,
        Point::new(line_x, plot.y),
        Point::new(line_x, plot.bottom()),
        theme.crosshair,
        theme.crosshair_width,
        4.0,
        3.0,
    );
    dash_line(
        list,
        Point::new(plot.x, line_y),
        Point::new(plot.right(), line_y),
        theme.crosshair,
        theme.crosshair_width,
        4.0,
        3.0,
    );
    // Price tag on this pane's price axis.
    let decimals = decimals_for_range(scale.sanitized().0, scale.sanitized().1);
    let price_tag = axis_tag_rect(pane_layout.price_axis, plot, y);
    if price_tag.is_finite_non_empty() {
        list.rounded_rect(price_tag, 2.0, Some(theme.crosshair_label_bg), None);
        // A free (interpolated) price carries the `+` prefix; OHLC-snapped prices do not.
        let label =
            if scale.mode == PriceScaleMode::Regular || scale.mode == PriceScaleMode::Logarithmic {
                format_price(crosshair.price, decimals)
            } else {
                scale.display_label(crosshair.price, decimals, pane.series.last_price())
            };
        let label = if crosshair.snapped {
            label
        } else {
            format!("+{label}")
        };
        push_label(
            list,
            price_tag,
            price_tag.y + 1.0,
            (price_tag.h - 2.0).max(0.0),
            &label,
            axis_style,
            theme.crosshair_label_text,
            TextAlign::Right,
        );
    }
    // Time tag on the shared time axis.
    let axis = layout.time_axis;
    if axis.is_finite_non_empty() && x >= axis.x - 0.5 && x <= axis.right() + 0.5 {
        let tf = PlotTransform::new(plot, pane.time_scale, scale.clone(), &pane.series);
        // Slot time stored by hover_update: bar open time for existing slots, extrapolated slot
        // time for empty slots to the right of the last candle.
        let time_ms = crosshair.time;
        let label = if tf.bar_step_ms < 86_400_000 {
            tz.format(time_ms, "%Y-%m-%d %H:%M")
        } else {
            tz.format(time_ms, "%Y-%m-%d")
        };
        let width = (label.chars().count() as f32 * (axis_style.size_px * 0.72) + 20.0)
            .max(52.0)
            .min(axis.w.max(0.0));
        if width > 0.0 {
            let left = (x - width * 0.5).clamp(axis.x, (axis.right() - width).max(axis.x));
            let height = (axis.h - 4.0).max(0.0);
            let tag = Rect::new(left, axis.y + 2.0, width, height);
            if tag.is_finite_non_empty() {
                list.rounded_rect(tag, 2.0, Some(theme.crosshair_label_bg), None);
                push_label(
                    list,
                    tag,
                    tag.y + 1.0,
                    (tag.h - 2.0).max(0.0),
                    &label,
                    axis_style,
                    theme.crosshair_label_text,
                    TextAlign::Center,
                );
            }
        }
    }
}

fn build_crosshair_overlay(chart: &Chart) -> DisplayList {
    let mut list = DisplayList::new();
    if !chart.theme.show_crosshair {
        return list;
    }
    let Some(crosshair) = &chart.crosshair else {
        return list;
    };
    let layout = compute_layout(chart);
    if layout.area.is_empty() {
        return list;
    }
    let (Some(pane), Some(pane_layout)) = (
        chart.panes.get(crosshair.pane),
        layout.plots.get(crosshair.pane),
    ) else {
        return list;
    };
    let scale = effective_price_scale(pane, pane_layout.main_plot);
    render_crosshair(
        &mut list,
        crosshair,
        pane,
        pane_layout,
        &scale,
        &layout,
        chart.resolved_timezone(),
        &chart.theme,
        &chart.theme.axis_style(),
    );
    list
}

fn render_splitter(list: &mut DisplayList, splitter: &Rect, theme: &ChartTheme) {
    if !splitter.is_finite_non_empty() {
        return;
    }
    let grip_width = 24.0f32.min(splitter.w);
    let grip_height = 4.0f32.min(splitter.h);
    let center_x = splitter.x + splitter.w * 0.5;
    let center_y = splitter.y + splitter.h * 0.5;
    list.rounded_rect(
        Rect::new(
            center_x - grip_width * 0.5,
            center_y - grip_height * 0.5,
            grip_width,
            grip_height,
        ),
        2.0,
        Some(theme.border),
        None,
    );
}
