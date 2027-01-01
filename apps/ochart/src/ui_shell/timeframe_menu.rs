//! TradingView-style grouped timeframe dropdown, Edit list and custom-interval entry.

use super::*;
use crate::timeframe_menu::{SEARCH_PLACEHOLDER, compact_rows, edit_list_rows};

/// Logical width of the floating interval menu.
const MENU_WIDTH: f32 = 460.0;
/// Logical height of the floating interval menu.
const MENU_HEIGHT: f32 = 500.0;
/// Horizontal offset aligned under the top-bar timeframe button.
const MENU_X: f32 = 204.0;
/// Vertical offset just below the top bar.
const MENU_Y: f32 = TOP_BAR_HEIGHT + 4.0;
/// Maximum characters of a capability note shown inline on a menu row.
const NOTE_CHARS: usize = 26;

/// Logical `(x, y, w, h)` rect of the floating timeframe menu for click-away handling.
pub(super) fn menu_rect(data: &AppData) -> (f32, f32, f32, f32) {
    let dpi = data.viewport.dpi_scale.max(0.5);
    let logical_w = data.viewport.width_px as f32 / dpi;
    let logical_h = data.viewport.height_px as f32 / dpi;
    let w = MENU_WIDTH.min((logical_w - 16.0).max(200.0));
    let h = MENU_HEIGHT.min((logical_h - MENU_Y - 12.0).max(180.0));
    (MENU_X.min((logical_w - w - 8.0).max(8.0)), MENU_Y, w, h)
}

fn short_note(note: &str) -> String {
    let trimmed = note.trim();
    if trimmed.chars().count() <= NOTE_CHARS {
        return trimmed.to_owned();
    }
    let clipped: String = trimmed.chars().take(NOTE_CHARS.saturating_sub(1)).collect();
    format!("{clipped}…")
}

/// Renders the floating grouped interval menu (base layer, above the shell, below dialogs).
pub(super) fn timeframe_menu(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let (x, y, w, h) = menu_rect(data);
    let pane = &data.panes[data.active_index()];
    let active = pane.config.timeframe;
    let is_live_source =
        !pane.config.is_dataset() && !pane.config.venue.eq_ignore_ascii_case(DEMO_VENUE);
    let descriptor = if is_live_source {
        data.venue_descriptors
            .get(&pane.config.venue.to_ascii_uppercase())
    } else {
        None
    };
    let rows = if data.timeframe_menu.edit_list {
        edit_list_rows(
            &data.settings.timeframe_favourites,
            &data.settings.timeframe_menu_intervals,
            descriptor,
            is_live_source,
        )
    } else {
        compact_rows(
            &data.settings.timeframe_favourites,
            &data.settings.timeframe_menu_intervals,
            descriptor,
            is_live_source,
            active,
        )
    };
    ui.floating_row(
        ids::tf_menu_panel(),
        FrameStyle::new()
            .fill(theme.surfaces.raised)
            .border(1.0, theme.borders.default)
            .radius(theme.radii.md)
            .padding(Insets::all(8.0))
            .gap(6.0),
        x,
        y,
        w,
        h,
        |ui| {
            ui.column_fill(id("tf_menu.body"), 6.0, |ui| {
                ui.row_centered(id("tf_menu.header"), 6.0, |ui| {
                    ui.text_input_with(
                        ids::tf_search_input(),
                        TextInputOptions::new(SEARCH_PLACEHOLDER).width((w - 132.0).max(120.0)),
                    );
                    ui.button(
                        ids::tf_edit_list_toggle(),
                        if data.timeframe_menu.edit_list {
                            "Done"
                        } else {
                            "Edit list"
                        },
                    );
                });
                if let Some(error) = data.timeframe_menu.error.as_deref() {
                    ui.styled_text(error, TypeToken::Caption, theme.status.danger);
                }
                ui.caption("Starred intervals persist; disabled entries explain source limits.");
                ui.scroll_area(id("tf_menu.list"), |ui| {
                    ui.column_gap(id("tf_menu.rows"), 1.0, |ui| {
                        let mut last_group: Option<&'static str> = None;
                        for (index, row) in rows.iter().enumerate() {
                            if row.group != last_group {
                                if last_group.is_some() {
                                    ui.space(0.0, 4.0);
                                }
                                if let Some(group) = row.group {
                                    ui.styled_text(group, TypeToken::Small, theme.text.muted);
                                }
                                last_group = row.group;
                            }
                            let note = if row.group == Some("FAVOURITES") && row.enabled {
                                String::new()
                            } else {
                                short_note(&row.note)
                            };
                            if data.timeframe_menu.edit_list {
                                ui.tooltip(&row.note, |ui| {
                                    ui.row_centered(ids::tf_row_container(index), 6.0, |ui| {
                                        ui.with_enabled(row.enabled, |ui| {
                                            ui.checkbox(
                                                ids::tf_row_check(index),
                                                row.shown,
                                                &row.label(),
                                            );
                                        });
                                        ui.spacer();
                                        if !row.enabled {
                                            ui.styled_text(
                                                &note,
                                                TypeToken::Small,
                                                theme.status.warning,
                                            );
                                            ui.spacer();
                                        }
                                        ui.icon_button_active(
                                            ids::tf_row_star(index),
                                            BuiltinIcon::Star,
                                            if row.starred {
                                                "Remove from favourites"
                                            } else {
                                                "Add to favourites"
                                            },
                                            row.starred,
                                        );
                                    });
                                });
                            } else {
                                ui.tooltip(&row.note, |ui| {
                                    ui.row_centered(ids::tf_row_container(index), 6.0, |ui| {
                                        ui.with_enabled(row.enabled, |ui| {
                                            if row.is_active() {
                                                ui.button_with_icon(
                                                    ids::tf_row(index),
                                                    BuiltinIcon::Check,
                                                    &row.label(),
                                                );
                                            } else {
                                                ui.button(ids::tf_row(index), &row.label());
                                            }
                                        });
                                        ui.spacer();
                                        ui.styled_text(
                                            &note,
                                            TypeToken::Small,
                                            if !row.enabled {
                                                theme.status.warning
                                            } else {
                                                theme.text.muted
                                            },
                                        );
                                        ui.icon_button_active(
                                            ids::tf_row_star(index),
                                            BuiltinIcon::Star,
                                            if row.starred {
                                                "Remove from favourites"
                                            } else {
                                                "Add to favourites"
                                            },
                                            row.starred,
                                        );
                                    });
                                });
                            }
                        }
                    });
                });
            });
        },
    );
}
