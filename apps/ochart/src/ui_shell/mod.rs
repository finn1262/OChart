//! Immediate-mode shell renderer: top bar, watchlist, chart pane grid, right tool rail, notice
//! banner, status strip and toasts. Built entirely from `ochart-ui` widgets plus small custom
//! vector icons.

use ochart_alerts::AlertEngine;
use ochart_core::Timeframe;
use ochart_core::civil::TimeZone;
use ochart_core::format::{decimals_for_range, format_price, format_time_short};
use ochart_engine::DrawingTool;
use ochart_render::Color;
use ochart_ui::painter::paint_icon;
use ochart_ui::{
    BuiltinIcon, DropdownOptions, EmptyStateOptions, FrameStyle, Insets, MenuItemOptions,
    StatusKind, TextInputOptions, Theme, ToastOptions, TypeToken, UiFrame, VirtualListConfig, id,
};

use crate::ids;
use crate::replay_ui::ReplayController;
use crate::state::{
    APP_NAME, AppData, BUILTIN_STUDIES, DEMO_SYMBOLS, DEMO_VENUE, FeedState, LayoutMode,
    NOTICE_BANNER_HEIGHT, PANE_HEADER_HEIGHT, PaneFeedState, PaneLoadState, PaneRuntime,
    STATUS_STRIP_HEIGHT, TOP_BAR_HEIGHT, VenueInfo,
};

mod chart_column;
mod overlays;
mod status_strip;
mod tool_rail;
mod top_bar;
mod watchlist;

use chart_column::chart_column;
use overlays::{drawing_context_menu, toasts};
use status_strip::status_strip;
use tool_rail::rail;
use top_bar::top_bar;
use watchlist::watchlist_panel;

/// Height of the replay control bar shown below the top bar while replay is active.
pub(crate) const REPLAY_BAR_HEIGHT: f32 = 36.0;

/// Marker fill color identifying the chart body placeholder of pane `index`.
pub(crate) fn marker_color(index: usize) -> Color {
    Color::rgba(1, 2, index as u8 + 1, 255)
}

/// Returns the pane index for a marker rect fill color, when it is one of ours.
pub(crate) fn marker_index(color: Color) -> Option<usize> {
    if color.r == 1 && color.g == 2 && color.a == 255 && color.b >= 1 && color.b <= 4 {
        Some(usize::from(color.b - 1))
    } else {
        None
    }
}

/// Filters the demo symbol list by a case-insensitive substring search.
pub(crate) fn filtered_symbols(query: &str) -> Vec<&'static str> {
    let needle = query.trim().to_ascii_lowercase();
    DEMO_SYMBOLS
        .iter()
        .copied()
        .filter(|symbol| needle.is_empty() || symbol.to_ascii_lowercase().contains(&needle))
        .collect()
}

/// Symbols offered by the symbol dropdown for `venue` (`DEMO` symbols or the venue's canonical
/// default symbols), filtered by a case-insensitive substring of `query`.
pub(crate) fn filter_symbols_for_venue(
    catalog: &[VenueInfo],
    venue: &str,
    query: &str,
) -> Vec<String> {
    let needle = query.trim().to_ascii_lowercase();
    let _ = DEMO_SYMBOLS;
    if venue.eq_ignore_ascii_case(DEMO_VENUE)
        || venue.eq_ignore_ascii_case(crate::state::DATASET_VENUE)
    {
        return filtered_symbols(query)
            .into_iter()
            .map(str::to_owned)
            .collect();
    }
    match crate::live_feed::venue_for(catalog, venue) {
        Some(info) => info
            .symbols
            .iter()
            .filter(|symbol| needle.is_empty() || symbol.to_ascii_lowercase().contains(&needle))
            .cloned()
            .collect(),
        None => Vec::new(),
    }
}

/// Symbol matches for the active pane's venue and the current search text.
pub(crate) fn filtered_symbols_for(data: &AppData, query: &str) -> Vec<String> {
    let venue = &data.panes[data.active_index()].config.venue;
    filter_symbols_for_venue(&data.venue_catalog, venue, query)
}

/// Formats a possibly negative zero percent with an explicit sign.
pub(crate) fn format_percent(value: f64) -> String {
    if !value.is_finite() {
        return String::from("--");
    }
    let value = if value.abs() < 0.005 { 0.0 } else { value };
    if value >= 0.0 {
        format!("+{value:.2}%")
    } else {
        format!("{value:.2}%")
    }
}

/// Renders the complete shell for one frame into `ui`.
pub(crate) fn build(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    alerts: &AlertEngine,
    replay: &ReplayController,
) {
    ui.stack(id("root"), |ui| {
        ui.page(
            id("shell"),
            0.0,
            |ui| top_bar(ui, data, alerts, replay),
            |ui| body(ui, data, replay),
            |ui| status_strip(ui, data, replay),
        );
        // Toasts float above the shell; while a modal dialog is open they are suppressed so
        // their overlay can never cover or intercept modal footer buttons.
        if data.dialog.is_none() {
            toasts(ui, data);
        }
        crate::dialogs::build(ui, data, alerts, replay);
        drawing_context_menu(ui, data);
    });
}

fn body(ui: &mut UiFrame<'_>, data: &AppData, replay: &ReplayController) {
    let theme = ui.theme().clone();
    let dpi = data.viewport.dpi_scale.max(0.5);
    let logical_w = data.viewport.width_px as f32 / dpi;
    let logical_h = data.viewport.height_px as f32 / dpi;
    let rail_w = theme.sizes.rail_width;
    let watch_w = theme.sizes.watchlist_width;
    let handle = theme.sizes.splitter;
    if data.show_watchlist {
        let rest_w = (logical_w - watch_w - handle).max(200.0);
        ui.split_h(
            id("body.split"),
            watch_w,
            160.0,
            420.0,
            |ui| watchlist_panel(ui, data),
            |ui| chart_rail_split(ui, data, replay, rest_w, logical_h, handle, rail_w),
        );
    } else {
        chart_rail_split(ui, data, replay, logical_w, logical_h, handle, rail_w);
    }
}

fn chart_rail_split(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    replay: &ReplayController,
    avail_w: f32,
    logical_h: f32,
    handle: f32,
    rail_w: f32,
) {
    let chart_w = (avail_w - handle - rail_w).max(220.0);
    ui.split_h(
        id("chart.rail.split"),
        chart_w,
        220.0,
        chart_w,
        |ui| chart_column(ui, data, replay, chart_w, logical_h, handle),
        |ui| rail(ui, data),
    );
}
