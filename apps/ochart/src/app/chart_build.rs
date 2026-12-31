//! Chart construction, theme scaling, drawing visibility/lock flags and display-list assembly
//! with study legends and alert lines.

use super::*;

use crate::chart_settings::{ChartSettings, clean_watermark_text};
use ochart_engine::MagnetMode;
use ochart_engine::Watermark;

/// Alpha applied to the theme's muted text colour for the default watermark.
const DEFAULT_WATERMARK_ALPHA: u8 = 0x59;

pub(crate) fn chart_theme(kind: ChartThemeKind, dpi: f32, active: bool) -> ChartTheme {
    let mut theme = ChartTheme::from_kind(kind);
    let scale = dpi.clamp(0.5, 4.0);
    theme.axis_font_px *= scale;
    theme.label_font_px *= scale;
    theme.axis_width *= scale;
    theme.time_axis_height *= scale;
    theme.pane_gap *= scale;
    theme.stroke_width = (theme.stroke_width * scale).max(1.0);
    theme.candle_stroke_width = (theme.candle_stroke_width * scale).max(1.0);
    theme.grid_width = (theme.grid_width * scale).max(1.0);
    theme.crosshair_width = (theme.crosshair_width * scale).max(1.0);
    if !active {
        theme.selection = Color::TRANSPARENT;
    }
    theme
}

/// DPI-scaled base palette for the active theme kind plus every chart settings override
/// (candle colours, gradient background, grid/crosshair/price-line/scale switches, axis text).
/// Resolved fresh every frame so dialog edits apply instantly without resetting chart state.
pub(crate) fn resolved_chart_theme(settings: &AppSettings, dpi: f32, active: bool) -> ChartTheme {
    resolved_chart_theme_with(settings, &settings.chart, dpi, active)
}

/// Resolves the theme from the active theme kind plus `chart` settings (the committed settings
/// or the open Chart settings dialog's live preview).
pub(crate) fn resolved_chart_theme_with(
    settings: &AppSettings,
    chart: &ChartSettings,
    dpi: f32,
    active: bool,
) -> ChartTheme {
    let mut theme = chart_theme(settings.theme.chart_kind(), dpi, active);
    chart.apply_to_theme(&mut theme);
    if !active {
        theme.selection = Color::TRANSPARENT;
    }
    theme
}

/// Resolved watermark for the current settings: `None` when hidden or when the sanitized text is
/// empty; otherwise the sanitized text (at most 40 characters) and resolved colour.
pub(crate) fn chart_watermark(settings: &ChartSettings, base: &ChartTheme) -> Option<Watermark> {
    if !settings.show_watermark {
        return None;
    }
    let text = clean_watermark_text(&settings.watermark_text);
    if text.is_empty() {
        return None;
    }
    let color = settings
        .watermark_color
        .unwrap_or_else(|| base.text_muted.with_alpha(DEFAULT_WATERMARK_ALPHA));
    Some(Watermark::new(text, color))
}

pub(super) fn build_chart(
    settings: &AppSettings,
    config: &PaneConfig,
    bars: &[ClosedBar],
    forming: Option<FormingBar>,
    area: Rect,
    dpi: f32,
) -> Chart {
    let key = config.display_key();
    let mut series = SeriesData::new(key, SeriesKind::Candles, bars.to_vec())
        .with_volume(true)
        .with_forming(forming)
        .with_irregular_time(config.timeframe.is_trade_defined());
    // Headroom so the first appended live closed bars extend the existing history buffer in
    // place instead of reallocating on the first closed update (amortized O(1) appends).
    series.bars.reserve(64);
    let mut chart = Chart::new(area, series);
    let base_theme = chart_theme(settings.theme.chart_kind(), dpi, true);
    chart.set_theme(resolved_chart_theme(settings, dpi, true));
    chart.watermark = chart_watermark(&settings.chart, &base_theme);
    let _ = chart.set_timezone(&settings.timezone);
    chart.set_magnet_mode(if settings.magnet {
        MagnetMode::Strong
    } else {
        MagnetMode::Off
    });
    for pane in &mut chart.panes {
        let mut scale = TimeScale::with_bar_width(DEFAULT_BAR_WIDTH_DIP * dpi.clamp(0.5, 4.0));
        scale.right_offset = 5.0;
        pane.time_scale = scale;
    }
    chart.refresh_scales();
    chart
}

impl App {
    pub(crate) fn attach_charts(&mut self, out: &mut UiOutput, dpi: f32) {
        let mut marker_rects: [Option<Rect>; MAX_PANES] = [None; MAX_PANES];
        for item in &out.display_list.items {
            if let ochart_render::DisplayItem::Rect {
                rect,
                radius,
                fill: Some(fill),
                border: None,
            } = item
                && *radius == 0.0
                && let Some(index) = ui_shell::marker_index(*fill)
                && index < MAX_PANES
            {
                marker_rects[index] = Some(*rect);
            }
        }
        let mut lists: Vec<Option<ochart_render::DisplayList>> = vec![None; MAX_PANES];
        let active_index = self.data.active_index();
        let timezone = self.data.effective_timezone().to_owned();
        let snap_held = self.modifiers.ctrl;
        let visible = self.data.visible_panes();
        // While the Chart settings dialog is open its live preview drives every pane; OK copies
        // the preview into the committed settings and Cancel simply drops it. The effective
        // settings are borrowed for the resolved themes, watermark and countdown before the
        // mutable pane loop, so no per-frame clone of ChartSettings is needed.
        let active_theme =
            resolved_chart_theme_with(&self.data.settings, self.data.effective_chart(), dpi, true);
        let inactive_theme =
            resolved_chart_theme_with(&self.data.settings, self.data.effective_chart(), dpi, false);
        let base_theme = chart_theme(self.data.settings.theme.chart_kind(), dpi, true);
        let watermark = chart_watermark(self.data.effective_chart(), &base_theme);
        let countdowns: [Option<i64>; MAX_PANES] = std::array::from_fn(|index| {
            if index < visible {
                self.countdown_for_pane(index)
            } else {
                None
            }
        });
        for pane in &mut self.data.panes {
            pane.chart.watermark = watermark.clone();
            pane.chart.countdown = None;
        }
        let catalog = &self.data.catalog;
        for index in 0..visible.min(MAX_PANES) {
            let Some(rect) = marker_rects[index] else {
                continue;
            };
            let Some(pane) = self.data.panes.get_mut(index) else {
                continue;
            };
            if pane.chart_rect != rect {
                pane.chart_rect = rect;
            }
            if pane.chart.area != rect {
                pane.chart.set_area(rect);
            }
            let theme = if index == active_index {
                active_theme.clone()
            } else {
                inactive_theme.clone()
            };
            pane.chart.set_theme(theme.clone());
            let _ = pane.chart.set_timezone(&timezone);
            // Keep the modifier snap state in sync even when a chart was rebuilt while Ctrl is
            // held (the press path already calls set_snap_modifier; this is a no-op then).
            let _ = pane.chart.set_snap_modifier(snap_held);
            pane.chart.countdown = countdowns[index];
            pane.chart.history_start = if crate::trade_bars::uses_trade_feed(pane.config.timeframe)
            {
                pane.tick_history_start_ms.map(|time| {
                    let stamp =
                        ochart_core::civil::TimeZone::utc().format(time, "%Y-%m-%d %H:%M UTC");
                    ochart_engine::HistoryStart::new(time, "History begins").with_detail(format!(
                        "{} history starts {stamp}",
                        if pane.config.timeframe.is_seconds() {
                            "Second"
                        } else if pane.config.timeframe.is_range() {
                            "Range"
                        } else {
                            "Tick"
                        }
                    ))
                })
            } else {
                None
            };
            let mut list = pane.chart.display_list_for_frame();
            let decimals = pane.price_decimals();
            crate::studies::append_legend_to_list(&mut list, pane, catalog, decimals, &theme);
            crate::alerts_ui::append_alert_lines(
                &mut list,
                &pane.config,
                self.alerts.engine.rules(),
                pane.chart.transform(0).as_ref(),
                &theme,
                decimals,
            );
            lists[index] = Some(list);
        }
        let old_items = std::mem::take(&mut out.display_list.items);
        let mut merged = Vec::with_capacity(old_items.len());
        for item in old_items {
            let mut replaced = false;
            if let ochart_render::DisplayItem::Rect {
                rect,
                radius,
                fill: Some(fill),
                border: None,
            } = &item
                && *radius == 0.0
                && let Some(index) = ui_shell::marker_index(*fill)
                && index < MAX_PANES
                && marker_rects[index] == Some(*rect)
            {
                if let Some(list) = lists[index].as_ref() {
                    merged.extend(list.items.iter().cloned());
                }
                replaced = true;
            }
            if !replaced {
                merged.push(item);
            }
        }
        out.display_list.items = merged;
    }
}
