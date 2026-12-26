//! Right watchlist panel: add/remove controls and the virtual quote list.

use super::*;

fn quote_cells(data: &AppData, symbol: &str, theme: &Theme) -> (String, String, Color) {
    match data.quotes.get(symbol) {
        Some(quote) => {
            let color = if quote.change_percent > 0.005 {
                theme.chart.up
            } else if quote.change_percent < -0.005 {
                theme.chart.down
            } else {
                theme.chart.neutral
            };
            (
                format!("{:.2}", quote.last),
                format_percent(quote.change_percent),
                color,
            )
        }
        None => (String::from("--"), String::from("--"), theme.text.muted),
    }
}

pub(super) fn watchlist_panel(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    ui.frame_box_fill(
        ids::wl_frame(),
        FrameStyle::new()
            .fill(theme.surfaces.panel)
            .padding(Insets::ZERO)
            .gap(0.0),
        |ui| {
            ui.frame_box(
                id("wl.head"),
                FrameStyle::new().padding(Insets::symmetric(12.0, 6.0)),
                |ui| {
                    ui.row_centered(id("wl.head.row"), 8.0, |ui| {
                        ui.label_strong("Watchlist");
                        ui.spacer();
                        ui.caption(&format!("{} symbols", data.watchlist.len()));
                    });
                },
            );
            ui.frame_box(
                id("wl.controls"),
                FrameStyle::new().padding(Insets::symmetric(12.0, 2.0)),
                |ui| {
                    ui.row_centered(id("wl.controls.row"), 6.0, |ui| {
                        let candidates = data.add_candidates();
                        let options: Vec<&str> = if candidates.is_empty() {
                            vec!["All added"]
                        } else {
                            candidates.clone()
                        };
                        let sel = data.wl_candidate.min(options.len().saturating_sub(1));
                        ui.dropdown_with(
                            ids::wl_candidate(),
                            &options,
                            sel,
                            DropdownOptions::new().width(104.0).label("Symbol to add"),
                        );
                        ui.with_enabled(!candidates.is_empty(), |ui| {
                            ui.button(ids::wl_add(), "Add");
                        });
                        ui.with_enabled(!data.watchlist.is_empty(), |ui| {
                            ui.tooltip("Remove the selected or active symbol", |ui| {
                                ui.icon_button(
                                    ids::wl_remove(),
                                    BuiltinIcon::Trash,
                                    "Remove symbol",
                                );
                            });
                        });
                    });
                },
            );
            if data.watchlist.is_empty() {
                ui.column_fill(id("wl.empty.wrap"), 0.0, |ui| {
                    ui.space(0.0, 24.0);
                    ui.empty_state(
                        ids::wl_empty(),
                        EmptyStateOptions::new(
                            BuiltinIcon::Chart,
                            "No symbols yet",
                            "Pick a demo symbol above and press Add to start tracking it.",
                        ),
                    );
                });
            } else {
                let selected = data.active_watchlist_index();
                let config = VirtualListConfig::new(28.0, data.watchlist.len())
                    .selected(selected)
                    .overscan(4);
                ui.virtual_list(ids::wl_list(), config, |ui, index| {
                    let symbol = data
                        .watchlist
                        .get(index)
                        .map(String::as_str)
                        .unwrap_or_default();
                    let (last, change, color) = quote_cells(data, symbol, &theme);
                    ui.label_strong(symbol);
                    ui.spacer();
                    ui.label(&last);
                    ui.styled_text(&change, TypeToken::Caption, color);
                });
            }
        },
    );
}
