//! Immediate-mode shell renderer: top bar, left drawing toolbar, chart pane grid, right
//! watchlist, notice banner, status strip and toasts. Built entirely from `ochart-ui` widgets
//! plus small custom vector icons. Layout: top toolbar across the top, drawing toolbar on the
//! far left, chart column in the centre (right price scale, bottom time scale) and the watchlist
//! on the right when shown.

use ochart_alerts::AlertEngine;
use ochart_core::Timeframe;
use ochart_core::civil::TimeZone;
use ochart_core::format::{format_price, format_time_short};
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
    APP_NAME, AppData, BUILTIN_STUDIES, DEMO_VENUE, FeedState, LayoutMode, NOTICE_BANNER_HEIGHT,
    PANE_HEADER_HEIGHT, PaneFeedState, PaneLoadState, PaneRuntime, STATUS_STRIP_HEIGHT,
    TOP_BAR_HEIGHT, VenueInfo,
};

mod chart_column;
mod overlays;
mod status_strip;
mod tool_rail;
mod top_bar;
pub(crate) mod venue_logo;
mod watchlist;

use crate::drawing_toolbar::toolbar_layout as favourites_toolbar_layout;
use chart_column::chart_column;
use overlays::{drawing_context_menu, price_scale_context_menu, toasts};
use status_strip::status_strip;
use tool_rail::rail;
use top_bar::top_bar;
use watchlist::watchlist_panel;

/// Height of the replay control bar shown below the top bar while replay is active.
pub(crate) const REPLAY_BAR_HEIGHT: f32 = 36.0;

/// Number of time timeframes at the start of the top-bar timeframe dropdown.
pub(crate) const TF_TIME_COUNT: usize = 8;
/// Index of the "Custom..." entry in the top-bar timeframe dropdown.
pub(crate) const TF_CUSTOM_INDEX: usize = TF_TIME_COUNT + 4;

/// Labels of the top-bar timeframe dropdown: the eight time timeframes, the four tick presets
/// (1T, 10T, 100T, 1000T) and the Custom... entry.
pub(crate) fn timeframe_dropdown_labels() -> Vec<String> {
    let mut labels: Vec<String> = Timeframe::ALL.iter().map(|tf| tf.code()).collect();
    labels.extend(Timeframe::TICK_PRESETS.iter().map(|tf| tf.code()));
    labels.push(String::from("Custom..."));
    labels
}

/// Dropdown index shown for a pane timeframe (custom non-preset tick sizes map to Custom...).
pub(crate) fn timeframe_dropdown_selection(timeframe: Timeframe) -> usize {
    if let Some(index) = Timeframe::ALL.iter().position(|tf| *tf == timeframe) {
        return index;
    }
    if let Some(index) = Timeframe::TICK_PRESETS
        .iter()
        .position(|tf| *tf == timeframe)
    {
        return TF_TIME_COUNT + index;
    }
    TF_CUSTOM_INDEX
}

/// Timeframe selected by dropdown index `index`, or None for the Custom... entry/out of range.
pub(crate) fn timeframe_for_dropdown_index(index: usize) -> Option<Timeframe> {
    if index < TF_TIME_COUNT {
        Timeframe::ALL.get(index).copied()
    } else {
        Timeframe::TICK_PRESETS.get(index - TF_TIME_COUNT).copied()
    }
}

/// Indices of the tick (and Custom...) dropdown entries, which are disabled when the active
/// pane source has no venue trade feed (DEMO, DATASET or an adapter without trades).
pub(crate) fn timeframe_dropdown_disabled(
    active: &crate::state::PaneConfig,
    catalog: &[VenueInfo],
) -> Vec<usize> {
    let supports_trades = !active.is_dataset()
        && !active.venue.eq_ignore_ascii_case(DEMO_VENUE)
        && crate::live_feed::venue_for(catalog, &active.venue)
            .is_some_and(|info| info.supports_trades);
    if supports_trades {
        Vec::new()
    } else {
        (TF_TIME_COUNT..=TF_CUSTOM_INDEX).collect()
    }
}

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
        // Draggable favourites toolbar floats above the chart and below toasts/dialogs; both
        // are suppressed while a modal dialog or the centred symbol search popup is open.
        if data.dialog.is_none() && !data.symbol_search.open {
            drawing_toolbar(ui, data);
            toasts(ui, data);
        }
        crate::dialogs::build(ui, data, alerts, replay);
        drawing_context_menu(ui, data);
        price_scale_context_menu(ui, data);
    });
}

/// Draggable floating favourites toolbar over the active chart pane: a drag-handle grip plus
/// one icon button per favourite drawing tool. Geometry is shared with input routing through
/// [`crate::drawing_toolbar`] so chart clicks outside its bounds fall through untouched.
fn drawing_toolbar(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let Some(layout) = favourites_toolbar_layout(data) else {
        return;
    };
    let active_pane = &data.panes[data.active_index()];
    let active_tool = active_pane.chart.drawing_tool;
    let favourites = data.settings.drawing_favourites.clone();
    ui.floating_row(
        ids::drawing_toolbar(),
        FrameStyle::new()
            .fill(theme.surfaces.panel)
            .border(theme.strokes.hairline, theme.borders.default)
            .radius(theme.radii.md)
            .padding(Insets::all(layout.padding))
            .gap(layout.gap),
        layout.x,
        layout.y,
        layout.w,
        layout.h,
        |ui| {
            ui.tooltip("Drag to move the favourites toolbar", |ui| {
                ui.icon_button(
                    ids::drawing_toolbar_handle(),
                    BuiltinIcon::Dots,
                    "Move favourites toolbar",
                );
            });
            for (index, tool) in favourites.iter().enumerate() {
                let tip = format!(
                    "{} ({}){}",
                    tool.label(),
                    tool_rail::tool_hint(*tool),
                    if *tool == active_tool {
                        " — active"
                    } else {
                        ""
                    }
                );
                ui.tooltip(&tip, |ui| {
                    ui.icon_button_active(
                        ids::drawing_toolbar_tool(index),
                        tool_rail::tool_icon(*tool),
                        tool.label(),
                        *tool == active_tool,
                    );
                });
            }
        },
    );
}

fn body(ui: &mut UiFrame<'_>, data: &AppData, replay: &ReplayController) {
    let theme = ui.theme().clone();
    let dpi = data.viewport.dpi_scale.max(0.5);
    let logical_w = data.viewport.width_px as f32 / dpi;
    let logical_h = data.viewport.height_px as f32 / dpi;
    let rail_w = tool_rail::rail_width(&theme, data);
    let watch_w = theme.sizes.watchlist_width;
    let handle = theme.sizes.splitter;
    // TradingView-style shell: drawing toolbar on the far left, chart column in the centre,
    // watchlist panel on the right when shown.
    ui.split_h(
        id("body.split"),
        rail_w,
        rail_w,
        rail_w,
        |ui| rail(ui, data),
        |ui| {
            let rest_w = (logical_w - rail_w - handle).max(220.0);
            if data.show_watchlist {
                let chart_w = (rest_w - handle - watch_w).max(220.0);
                ui.split_h(
                    id("chart.watch.split"),
                    chart_w,
                    220.0,
                    chart_w,
                    |ui| chart_column(ui, data, replay, chart_w, logical_h, handle),
                    |ui| watchlist_panel(ui, data),
                );
            } else {
                chart_column(ui, data, replay, rest_w, logical_h, handle);
            }
        },
    );
}
