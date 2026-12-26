//! Centred multi-source symbol search popup: a large centred modal overlay with a focused
//! search field, source and market-type filters, a virtualized result list across every live
//! venue and a footer with key hints and counts.

use ochart_adapters::MarketType;
use ochart_render::Color;
use ochart_ui::{
    BuiltinIcon, DropdownOptions, EmptyStateOptions, FrameStyle, Insets, ModalOptions,
    TextInputOptions, Theme, UiFrame, VirtualListConfig, id,
};

use crate::ids;
use crate::state::{AppData, SYMBOL_SEARCH_ROW_HEIGHT, symbol_search_list_height};
use crate::ui_shell::venue_logo::paint_venue_badge;

/// Accent colour of a market-type badge.
fn market_color(kind: MarketType, theme: &Theme) -> Color {
    match kind {
        MarketType::Spot => theme.text.secondary,
        MarketType::Perpetual => theme.status.warning,
        MarketType::Future => theme.status.info,
    }
}

/// Renders the symbol search modal when it is open.
pub(crate) fn symbol_search_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let dpi = data.viewport.dpi_scale.max(0.5);
    let logical_h = data.viewport.height_px as f32 / dpi;
    let list_h = symbol_search_list_height(logical_h);
    let state = &data.symbol_search;
    ui.modal_with(
        ids::symbol_search_modal(),
        ModalOptions::new("Search symbols").width(720.0),
        |ui| {
            ui.text_input_with(
                ids::symbol_search_input(),
                TextInputOptions::new("Search ticker, description or base asset")
                    .label("Search symbols")
                    .fill(),
            );
            let mut source_labels: Vec<&str> = Vec::with_capacity(data.venue_catalog.len() + 1);
            source_labels.push("All sources");
            for info in &data.venue_catalog {
                source_labels.push(info.display_name.as_str());
            }
            let source_index = state
                .source
                .as_deref()
                .and_then(|code| {
                    data.venue_catalog
                        .iter()
                        .position(|info| info.code.eq_ignore_ascii_case(code))
                })
                .map_or(0, |position| position + 1);
            let mut market_labels: Vec<&str> = Vec::with_capacity(state.market_types.len() + 1);
            market_labels.push("All types");
            for kind in &state.market_types {
                market_labels.push(kind.label());
            }
            let market_index = state
                .market
                .and_then(|kind| {
                    state
                        .market_types
                        .iter()
                        .position(|candidate| *candidate == kind)
                })
                .map_or(0, |position| position + 1);
            ui.row_gap(id("symbol_search.filters"), 8.0, |ui| {
                ui.dropdown_with(
                    ids::symbol_search_source(),
                    &source_labels,
                    source_index,
                    DropdownOptions::new().width(176.0).label("Source"),
                );
                ui.dropdown_with(
                    ids::symbol_search_market(),
                    &market_labels,
                    market_index,
                    DropdownOptions::new().width(156.0).label("Market type"),
                );
                ui.spacer();
            });
            if state.rows.is_empty() {
                ui.frame_box(
                    ids::symbol_search_empty(),
                    FrameStyle::new()
                        .fill(theme.surfaces.panel)
                        .padding(Insets::ZERO)
                        .gap(0.0),
                    |ui| {
                        ui.space(0.0, (list_h - 120.0).max(24.0));
                        ui.empty_state(
                            ids::symbol_search_empty().child("state"),
                            EmptyStateOptions::new(
                                BuiltinIcon::Search,
                                "No matching symbols",
                                "Try another ticker, description or base asset, or clear the source and market filters.",
                            ),
                        );
                    },
                );
            } else {
                let selected = (state.selected < state.rows.len()).then_some(state.selected);
                let config = VirtualListConfig::new(SYMBOL_SEARCH_ROW_HEIGHT, state.rows.len())
                    .selected(selected)
                    .overscan(3)
                    .height(list_h);
                ui.virtual_list(ids::symbol_search_list(), config, |ui, index| {
                    let Some(row) = state.rows.get(index) else {
                        return;
                    };
                    let venue = row.venue();
                    let source_name = data
                        .venue_catalog
                        .iter()
                        .find(|info| info.code.eq_ignore_ascii_case(venue))
                        .map_or(venue, |info| info.display_name.as_str());
                    let market = row.market_type();
                    let badge_color = market_color(market, &theme);
                    ui.label_strong(row.ticker());
                    ui.label_secondary(row.description());
                    ui.badge(
                        id("symbol_search.row.badge"),
                        market.label(),
                        badge_color,
                        theme.surfaces.input,
                        badge_color,
                    );
                    ui.spacer();
                    ui.label_secondary(source_name);
                    ui.custom(20.0, 20.0, |p| paint_venue_badge(p, venue, 20.0));
                });
            }
            ui.row_gap(id("symbol_search.footer"), 8.0, |ui| {
                ui.caption("Up/Down Navigate  Enter Open  Esc Close");
                ui.spacer();
                ui.caption(&state.summary);
            });
        },
    );
}
