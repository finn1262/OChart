//! Small confirm/input dialogs: workspace import confirmation, drawing text editor and
//! workspace recovery details.

use super::*;

pub(super) fn workspace_import_confirm_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let Some(pending) = data.export.pending_workspace.as_ref() else {
        return;
    };
    let doc = &pending.document;
    let mode = pending.mode;
    ui.modal_with(
        ids::dlg_ws_import(),
        ModalOptions::new("Import workspace").width(600.0),
        |ui| {
            ui.subheading(&format!("Confirm {} workspace import", mode.label()));
            ui.caption(&format!("Source: {}", pending.path));
            ui.label(&format!(
                "Document: {} watchlist(s), {} layout(s), {} studies, {} drawings, {} alert rule(s), {} dataset record(s)",
                doc.watchlists.len(),
                doc.layouts.len(),
                doc.studies.len(),
                doc.drawings.len(),
                doc.alerts.len(),
                doc.datasets.len()
            ));
            match mode {
                crate::export::WorkspaceImportMode::Replace => {
                    ui.styled_text(
                        "Replace discards the current workspace preferences, watchlist, studies and drawings, and installs the imported document.",
                        TypeToken::Caption,
                        theme.status.warning,
                    );
                }
                crate::export::WorkspaceImportMode::Merge => {
                    ui.styled_text(
                        "Merge keeps the current workspace and adds imported watchlists, studies, drawings and datasets; conflicting ids receive fresh imported ids and imported studies/drawings are bound to the active layout.",
                        TypeToken::Caption,
                        theme.status.info,
                    );
                }
            }
            ui.space(0.0, 4.0);
            ui.row_centered(id("ws_import.footer"), 8.0, |ui| {
                ui.button(ids::ws_import_cancel(), "Cancel");
                ui.spacer();
                ui.primary_button(
                    ids::ws_import_confirm(),
                    &format!("{} workspace", mode.label()),
                );
            });
        },
    );
}

pub(super) fn drawing_text_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    ui.modal_with(
        ids::dlg_drawing_text(),
        ModalOptions::new("Drawing text").width(500.0),
        |ui| {
            ui.text_input_with(
                ids::drawing_text_input(),
                TextInputOptions::new("Text shown on the drawing")
                    .label("Drawing text")
                    .fill(),
            );
            ui.caption("Applied as an undoable edit. Up to 512 bytes (UTF-8); empty text renders the placeholder (text).");
            ui.space(0.0, 4.0);
            ui.row_centered(id("drawing.text.footer"), 8.0, |ui| {
                ui.button(ids::drawing_text_cancel(), "Cancel");
                ui.spacer();
                ui.primary_button(ids::drawing_text_apply(), "Apply");
            });
            let _ = data;
        },
    );
}

pub(super) fn drawing_properties_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let Some(form) = data.drawing_properties.as_ref() else {
        return;
    };
    let line_style_labels: Vec<&str> = ochart_engine::LineStyle::ALL
        .iter()
        .map(|style| style.label())
        .collect();
    let preset_names = [
        "Blue", "Green", "Red", "Amber", "Purple", "Orange", "White", "Gray",
    ];
    ui.modal_with(
        ids::dlg_drawing_properties(),
        ModalOptions::new("Drawing properties").width(560.0),
        |ui| {
            ui.styled_text(
                "Restyle, lock, hide or rename the selected drawing. Apply commits every change as one undoable edit.",
                TypeToken::Caption,
                theme.text.muted,
            );
            // The first focusable control is a toggle (not a text input), so opening the dialog
            // lands focus on a non-input control and the first Escape closes it.
            ui.row_centered(id("drawing_prop.row.flags"), 12.0, |ui| {
                ui.tooltip("Locked drawings cannot be selected, moved or reshaped", |ui| {
                    ui.toggle(ids::drawing_prop_lock(), form.locked, "Locked");
                });
                ui.tooltip("Hidden drawings are not painted or hit-tested", |ui| {
                    ui.toggle(ids::drawing_prop_visible(), form.visible, "Visible");
                });
            });
            ui.row_centered(id("drawing_prop.row.color"), 8.0, |ui| {
                ui.caption("Colour");
                ui.spacer();
                ui.tooltip("Stroke colour as #RRGGBB or #RRGGBBAA", |ui| {
                    ui.text_input_with(
                        ids::drawing_prop_color(),
                        TextInputOptions::new("#3B82F6")
                            .label("Colour")
                            .width(140.0),
                    );
                });
            });
            for (row, range) in [(0usize, 0usize..4usize), (1usize, 4usize..8usize)] {
                ui.row_centered(id(&format!("drawing_prop.row.presets.{row}")), 6.0, |ui| {
                    if row == 0 {
                        ui.caption("Presets");
                    } else {
                        ui.caption(" ");
                    }
                    ui.spacer();
                    for index in range {
                        let Some(preset) = crate::state::DRAWING_COLOR_PRESETS.get(index) else {
                            continue;
                        };
                        let label = preset_names.get(index).copied().unwrap_or("Colour");
                        let hex = crate::chart_settings::format_hex_color(*preset);
                        ui.tooltip(&format!("Set colour to {hex}"), |ui| {
                            ui.button(ids::drawing_prop_color_preset(index), label);
                        });
                    }
                });
            }
            ui.row_centered(id("drawing_prop.row.opacity"), 8.0, |ui| {
                ui.caption("Opacity (0-100%)");
                ui.spacer();
                ui.tooltip("0 is fully transparent, 100 fully opaque", |ui| {
                    ui.text_input_with(
                        ids::drawing_prop_opacity(),
                        TextInputOptions::new("100")
                            .label("Opacity percent")
                            .width(90.0),
                    );
                });
            });
            ui.row_centered(id("drawing_prop.row.width"), 8.0, |ui| {
                ui.caption("Line width (0.5-8 px)");
                ui.spacer();
                ui.tooltip("Stroke width in logical pixels (0.5 to 8.0)", |ui| {
                    ui.text_input_with(
                        ids::drawing_prop_width(),
                        TextInputOptions::new("1.5")
                            .label("Line width")
                            .width(90.0),
                    );
                });
            });
            ui.row_centered(id("drawing_prop.row.line_style"), 8.0, |ui| {
                ui.caption("Line style");
                ui.spacer();
                ui.dropdown_with(
                    ids::drawing_prop_line_style(),
                    &line_style_labels,
                    form.line_style.min(line_style_labels.len().saturating_sub(1)),
                    DropdownOptions::new()
                        .width(140.0)
                        .label("Line style"),
                );
            });
            if form.edit_text {
                ui.text_input_with(
                    ids::drawing_prop_text(),
                    TextInputOptions::new("Text shown on the drawing")
                        .label("Text")
                        .fill(),
                );
            }
            if let Some(error) = &form.error {
                ui.styled_text(error, TypeToken::Caption, theme.status.danger);
            }
            ui.space(0.0, 4.0);
            ui.row_centered(id("drawing_prop.footer"), 8.0, |ui| {
                ui.danger_button(ids::drawing_prop_delete(), "Delete");
                ui.spacer();
                ui.button(ids::drawing_prop_cancel(), "Cancel");
                ui.primary_button(ids::drawing_prop_apply(), "Apply");
            });
        },
    );
}

pub(super) fn tick_count_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    ui.modal_with(
        ids::dlg_tick_count(),
        ModalOptions::new("Custom tick bar size").width(480.0),
        |ui| {
            ui.text_input_with(
                ids::tick_count_input(),
                TextInputOptions::new("Trades per bar (1-1,000,000)")
                    .label("Trades per bar")
                    .fill(),
            );
            ui.caption("Each tick bar closes exactly on the Nth trade: open = first trade price, close = Nth trade price. Tick bars need a live venue trade feed and have no fixed-time candle countdown.");
            if let Some(error) = data.tick_count_error.as_deref() {
                ui.styled_text(error, TypeToken::Caption, theme.status.danger);
            }
            ui.space(0.0, 4.0);
            ui.row_centered(id("tick_count.footer"), 8.0, |ui| {
                ui.button(ids::tick_count_cancel(), "Cancel");
                ui.spacer();
                ui.primary_button(ids::tick_count_apply(), "Apply");
            });
        },
    );
}

pub(super) fn recovery_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    ui.modal_with(
        ids::dlg_recovery(),
        ModalOptions::new("Workspace recovery").width(580.0),
        |ui| {
            let notices: Vec<String> = data
                .recovery_notice
                .as_ref()
                .map(|notice| {
                    let mut lines = notice.details.clone();
                    lines.extend(notice.warnings.iter().cloned());
                    lines
                })
                .unwrap_or_else(|| vec![String::from("No recovery details recorded.")]);
            ui.row_centered(id("recovery.banner"), 8.0, |ui| {
                ui.custom(16.0, 16.0, |p| {
                    paint_icon(p, BuiltinIcon::Warning, 0.0, 0.0, 16.0, theme.status.warning);
                });
                ui.label("OChart repaired or preserved workspace files while opening. Nothing was deleted; corrupt files were kept beside the workspace and invalid saved drawings or studies were skipped.");
            });
            ui.scroll_area(id("recovery.list"), |ui| {
                for (index, line) in notices.iter().enumerate() {
                    let _ = ui.label(&format!("{}. {line}", index + 1));
                }
            });
            ui.row_centered(id("recovery.footer"), 8.0, |ui| {
                ui.spacer();
                ui.primary_button(ids::recovery_close(), "Close");
            });
        },
    );
}
