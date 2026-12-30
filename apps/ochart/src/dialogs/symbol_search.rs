//! Centred multi-source symbol search popup: focused search field with Clear, category chip
//! and loaded-value filter dropdowns, virtualized grouped results with highlighted matches,
//! OChart vector venue badges, market badges, source names and failed-source notices.

use ochart_adapters::{AssetClass, ExchangeType, MarketType};
use ochart_render::Color;
use ochart_ui::{
    BuiltinIcon, DropdownOptions, EmptyStateOptions, FrameStyle, Insets, ModalOptions,
    TextInputOptions, Theme, UiFrame, VirtualListConfig, id,
};

use crate::ids;
use crate::state::DisplayRowRef;
use crate::state::{AppData, SYMBOL_SEARCH_ROW_HEIGHT, symbol_search_list_height};
use crate::ui_shell::venue_logo::paint_venue_badge;

/// Market badge text shown on a result row ("Spot"/"Perp"/"Future").
fn market_badge_label(kind: MarketType) -> &'static str {
    kind.label()
}

/// Accent colour of a market-type badge.
fn market_color(kind: MarketType, theme: &Theme) -> Color {
    match kind {
        MarketType::Spot => theme.text.secondary,
        MarketType::Perpetual => theme.status.warning,
        MarketType::Future => theme.status.info,
    }
}

/// Category chip label from the loaded asset class.
fn category_label(kind: AssetClass) -> &'static str {
    match kind {
        AssetClass::Crypto => "Crypto",
    }
}

/// Exchange-type dropdown label.
fn exchange_label(kind: ExchangeType) -> &'static str {
    kind.label()
}

/// Human source name for a canonical venue code (falls back to the code itself).
fn source_name<'a>(data: &'a AppData, venue: &'a str) -> &'a str {
    data.venue_catalog
        .iter()
        .find(|info| info.code.eq_ignore_ascii_case(venue))
        .map_or(venue, |info| info.display_name.as_str())
}

/// Renders one hit row (grouped or ungrouped) inside the virtual list.
fn render_hit(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    hit: &crate::symbol_search::SearchHit,
    theme: &Theme,
    indent: f32,
) {
    if indent > 0.0 {
        ui.space(indent, 0.0);
    }
    let venue = hit.venue.as_str();
    let market = hit.symbol.market_type();
    let badge_color = market_color(market, theme);
    ui.grid(id("symbol_search.row.grid"), 2, 8.0, |ui| {
        ui.row_gap(id("symbol_search.row.main"), 8.0, |ui| {
            ui.custom(20.0, 20.0, |p| paint_venue_badge(p, venue, 20.0));
            ui.column_gap(id("symbol_search.row.body"), 1.0, |ui| {
                ui.row_gap(id("symbol_search.row.heading"), 6.0, |ui| {
                    ui.label_highlighted(
                        hit.symbol.symbol(),
                        &hit.symbol_highlights,
                        theme.text.primary,
                        theme.accent.text,
                    );
                    ui.badge(
                        id("symbol_search.row.market"),
                        market_badge_label(market),
                        badge_color,
                        theme.surfaces.input,
                        badge_color,
                    );
                    if let Some(expiry) = hit.symbol.expiry() {
                        ui.badge(
                            id("symbol_search.row.expiry"),
                            &expiry.to_string(),
                            theme.text.secondary,
                            theme.surfaces.input,
                            theme.text.secondary,
                        );
                    }
                });
                ui.label_highlighted(
                    hit.symbol.description(),
                    &hit.description_highlights,
                    theme.text.secondary,
                    theme.text.primary,
                );
            });
        });
        ui.row_gap(id("symbol_search.row.source"), 6.0, |ui| {
            ui.spacer();
            ui.label_ellipsis(source_name(data, venue));
            ui.custom(18.0, 18.0, |p| paint_venue_badge(p, venue, 18.0));
        });
    });
}

/// Renders the collapsed or expanded group header with its '+N' / '-N' control.
fn render_group(
    ui: &mut UiFrame<'_>,
    ticker: &str,
    hits: &[crate::symbol_search::SearchHit],
    expanded: bool,
    theme: &Theme,
) {
    let Some(first) = hits.first() else {
        return;
    };
    let extra = hits.len().saturating_sub(1);
    ui.grid(id("symbol_search.group.grid"), 2, 8.0, |ui| {
        ui.row_gap(id("symbol_search.group.main"), 8.0, |ui| {
            ui.custom(20.0, 20.0, |p| paint_venue_badge(p, &first.venue, 20.0));
            ui.column_gap(id("symbol_search.group.body"), 1.0, |ui| {
                ui.row_gap(id("symbol_search.group.heading"), 6.0, |ui| {
                    ui.label_highlighted(
                        ticker,
                        &first.symbol_highlights,
                        theme.text.primary,
                        theme.accent.text,
                    );
                    let toggle_label = if expanded {
                        format!("-{extra}")
                    } else {
                        format!("+{extra}")
                    };
                    ui.badge(
                        ids::symbol_search_group_toggle(ticker),
                        &toggle_label,
                        theme.accent.text,
                        theme.accent.subtle,
                        theme.accent.text,
                    );
                });
                ui.label_ellipsis(first.symbol.description());
            });
        });
        ui.row_gap(id("symbol_search.group.source"), 6.0, |ui| {
            ui.spacer();
            ui.label_ellipsis(&format!("{} sources", hits.len()));
            ui.custom(18.0, 18.0, |p| paint_venue_badge(p, &first.venue, 18.0));
        });
    });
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
        ModalOptions::new("Search symbols").width(760.0),
        |ui| {
            ui.row_gap(id("symbol_search.query_row"), 6.0, |ui| {
                ui.text_input_with(
                    ids::symbol_search_input(),
                    TextInputOptions::new("Search ticker, description or base asset")
                        .label("Search symbols")
                        .width(636.0),
                );
                ui.button(ids::symbol_search_clear(), "Clear");
            });
            let mut source_labels: Vec<String> = Vec::with_capacity(state.available_sources.len() + 1);
            source_labels.push(String::from("All sources"));
            for code in &state.available_sources {
                source_labels.push(source_name(data, code).to_owned());
            }
            let source_index = state
                .filters
                .source
                .as_deref()
                .and_then(|code| {
                    state
                        .available_sources
                        .iter()
                        .position(|candidate| candidate.eq_ignore_ascii_case(code))
                })
                .map_or(0, |position| position + 1);
            let mut market_labels: Vec<&str> = Vec::with_capacity(state.available_market_types.len() + 1);
            market_labels.push("All types");
            for kind in &state.available_market_types {
                market_labels.push(kind.label());
            }
            let market_index = state
                .filters
                .market_type
                .and_then(|kind| {
                    state
                        .available_market_types
                        .iter()
                        .position(|candidate| *candidate == kind)
                })
                .map_or(0, |position| position + 1);
            let mut exchange_labels: Vec<&str> =
                Vec::with_capacity(state.available_exchange_types.len() + 1);
            exchange_labels.push("All exchanges");
            for kind in &state.available_exchange_types {
                exchange_labels.push(exchange_label(*kind));
            }
            let exchange_index = state
                .filters
                .exchange_type
                .and_then(|kind| {
                    state
                        .available_exchange_types
                        .iter()
                        .position(|candidate| *candidate == kind)
                })
                .map_or(0, |position| position + 1);
            ui.row_gap(id("symbol_search.filters"), 8.0, |ui| {
                if let Some(category) = state.available_categories.first().copied() {
                    ui.button(ids::symbol_search_category(), category_label(category));
                    if state.filters.category.is_some() {
                        ui.button(ids::symbol_search_category_clear(), "×");
                    }
                }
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
                    DropdownOptions::new().width(132.0).label("Type"),
                );
                ui.dropdown_with(
                    ids::symbol_search_exchange_type(),
                    &exchange_labels,
                    exchange_index,
                    DropdownOptions::new().width(132.0).label("Exchange type"),
                );
                ui.spacer();
            });
            if let Some(notice) = state.notices.first() {
                let short: String = notice.chars().take(96).collect();
                let label = if notice.chars().count() > 96 {
                    format!("{short}…")
                } else {
                    short
                };
                ui.row_gap(ids::symbol_search_notices(), 6.0, |ui| {
                    ui.badge(
                        id("symbol_search.notice.badge"),
                        "Refresh failed",
                        theme.status.warning,
                        theme.surfaces.panel,
                        theme.status.warning,
                    );
                    ui.caption(&label);
                    ui.spacer();
                    if state.notices.len() > 1 {
                        ui.caption(&format!("+{} more", state.notices.len() - 1));
                    }
                });
            }
            if state.display_map.is_empty() {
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
                                "Try another ticker, description or base asset, or clear the filters.",
                            ),
                        );
                    },
                );
            } else {
                let selected = (state.selected < state.display_map.len()).then_some(state.selected);
                let config = VirtualListConfig::new(SYMBOL_SEARCH_ROW_HEIGHT, state.display_map.len())
                    .selected(selected)
                    .overscan(3)
                    .height(list_h);
                ui.virtual_list(ids::symbol_search_list(), config, |ui, index| {
                    match state.display_row(index) {
                        Some(DisplayRowRef::Hit(hit)) => render_hit(ui, data, hit, &theme, 0.0),
                        Some(DisplayRowRef::GroupHit(hit)) => {
                            render_hit(ui, data, hit, &theme, 12.0)
                        }
                        Some(DisplayRowRef::Group {
                            ticker, hits, expanded, ..
                        }) => render_group(ui, ticker, hits, expanded, &theme),
                        None => {}
                    }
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
