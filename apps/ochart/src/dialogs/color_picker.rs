//! Colour picker modal shown above the Chart settings dialog: preset swatch grid, validated
//! hex input and opacity control for one chart colour field.
//!
//! Every pick edits the dialog's live preview immediately. Invalid hex text shows an inline
//! error and keeps the previous preview colour. "Use theme default" clears the override so the
//! field follows the active theme again. Done, Esc, the close button and scrim clicks close the
//! picker and return to the dialog with the already-previewed colour kept.

use super::*;

use crate::chart_settings::{PRESET_COLORS, format_hex_color};

pub(super) fn color_picker_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let Some(dialog) = data.chart_dialog.as_ref() else {
        return;
    };
    let Some(picker) = dialog.picker.as_ref() else {
        return;
    };
    let field = picker.field();
    let current = picker.current(&dialog.preview);
    let current_hex = format_hex_color(current);
    let error = picker.error().map(str::to_owned);
    let selected_preset = picker.selected_preset(&dialog.preview);
    let title = format!("Colour: {}", field.label());
    let suffix = if picker.using_default() {
        " (theme default)"
    } else {
        ""
    };
    let current_label = format!("{current_hex}{suffix}");
    let opacity = picker.opacity();
    ui.modal_with(
        ids::dlg_chart_color_picker(),
        ModalOptions::new(&title).width(440.0),
        |ui| {
            ui.caption(
                "Picking updates the chart preview immediately. Hex accepts #RRGGBB or #RRGGBBAA; invalid input keeps the previous colour.",
            );
            ui.row_centered(id("chart_picker.current_row"), 8.0, |ui| {
                ui.caption("Current");
                ui.custom_with_id(ids::chart_picker_preview(), 56.0, 24.0, |p| {
                    let (w, h) = p.size();
                    p.rounded_rect(
                        0.5,
                        0.5,
                        (w - 1.0).max(0.0),
                        (h - 1.0).max(0.0),
                        4.0,
                        Some(current),
                        Some((1.0, theme.borders.strong)),
                    );
                });
                ui.label_strong(&current_label);
                ui.spacer();
            });
            ui.label_secondary("Presets");
            ui.grid(id("chart_picker.presets"), 6, 6.0, |ui| {
                for (index, preset) in PRESET_COLORS.iter().copied().enumerate() {
                    let hex = format_hex_color(preset);
                    ui.swatch(
                        ids::chart_picker_preset(index),
                        preset,
                        &hex,
                        selected_preset == Some(index),
                    );
                }
            });
            ui.row_centered(id("chart_picker.hex_row"), 8.0, |ui| {
                ui.caption("Hex");
                ui.spacer();
                ui.text_input_with(
                    ids::chart_picker_hex_input(),
                    TextInputOptions::new("#RRGGBB or #RRGGBBAA")
                        .label("Hex colour")
                        .width(220.0),
                );
            });
            match error {
                Some(message) => {
                    ui.styled_text(&message, TypeToken::Caption, theme.status.danger);
                }
                None => {
                    ui.caption(
                        "6 digits (#RRGGBB) or 8 with alpha (#RRGGBBAA); leaving the field empty is invalid, use \"Use theme default\" to clear the override.",
                    );
                }
            }
            ui.row_centered(id("chart_picker.opacity_row"), 8.0, |ui| {
                ui.slider_with(
                    ids::chart_picker_opacity_slider(),
                    opacity,
                    0.0,
                    100.0,
                    1.0,
                    SliderOptions::new()
                        .width(170.0)
                        .label("Opacity")
                        .show_value(false),
                );
                ui.spacer();
                ui.numeric_input_with(
                    ids::chart_picker_opacity_input(),
                    f64::from(opacity),
                    NumericInputOptions::new()
                        .range(0.0, 100.0)
                        .step(1.0)
                        .decimals(0)
                        .label("Opacity percent")
                        .width(104.0),
                );
            });
            ui.caption(
                "Opacity 0-100% sets the alpha channel; preset swatches keep the current opacity.",
            );
            ui.row_centered(id("chart_picker.footer"), 8.0, |ui| {
                ui.button(ids::chart_picker_default(), "Use theme default");
                ui.spacer();
                ui.primary_button(ids::chart_picker_done(), "Done");
            });
        },
    );
}
