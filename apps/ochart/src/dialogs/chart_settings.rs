//! Chart settings dialog: candle colours, background mode/colours, grid, crosshair, scales,
//! price line, countdown, timezone, status-line OHLC and watermark. Every control applies
//! instantly to all pane charts and persists with the next autosave; Reset defaults restores
//! the theme appearance and UTC immediately.
//!
//! The controls are arranged in two equal columns so the whole dialog (including the footer
//! Reset defaults / Done buttons) fits a 1440x900 window without scrolling; on shorter windows
//! the modal body scrolls like every other tall dialog.

use super::*;

use crate::chart_settings::{BackgroundMode, ChartColorField, format_hex_color};
use ochart_engine::ChartTheme;

fn color_row(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    base_theme: &ChartTheme,
    field: ChartColorField,
) {
    let theme = ui.theme().clone();
    let resolved = data.settings.chart.resolved_color(field, base_theme);
    let resolved_hex = format_hex_color(resolved);
    let key = field.key();
    let error = data.chart_form.error(field).map(str::to_owned);
    ui.row_centered(ids::chart_color_input(key).child("row"), 6.0, |ui| {
        ui.caption(field.label());
        ui.spacer();
        let placeholder = resolved_hex.clone();
        ui.tooltip(
            &format!(
                "{} override as #RRGGBB or #RRGGBBAA. Leave empty for the theme default ({}).",
                field.label(),
                resolved_hex
            ),
            |ui| {
                ui.text_input_with(
                    ids::chart_color_input(key),
                    TextInputOptions::new(&placeholder)
                        .label(field.label())
                        .width(138.0),
                );
            },
        );
        ui.custom_with_id(ids::chart_color_swatch(key), 24.0, 24.0, |p| {
            let (w, h) = p.size();
            p.rounded_rect(
                0.5,
                0.5,
                (w - 1.0).max(0.0),
                (h - 1.0).max(0.0),
                3.0,
                Some(resolved),
                Some((1.0, theme.borders.strong)),
            );
        });
    });
    if let Some(message) = error {
        ui.styled_text(&message, TypeToken::Caption, theme.status.danger);
    }
}

pub(super) fn chart_settings_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let base_theme = crate::app::chart_theme(data.settings.theme.chart_kind(), 1.0, true);
    let chart = &data.settings.chart;
    ui.modal_with(
        ids::dlg_chart_settings(),
        ModalOptions::new("Chart settings").width(720.0),
        |ui| {
            ui.styled_text(
                "Changes apply immediately to every pane chart and save with the workspace. Empty colour fields use the active theme default shown in the swatch and placeholder.",
                TypeToken::Caption,
                theme.text.muted,
            );
            ui.grid(id("chart_settings.columns"), 2, 16.0, |ui| {
                ui.column_gap(id("chart_settings.col.left"), 4.0, |ui| {
                    // The first focusable control is the grid toggle (not a text input), so
                    // opening the dialog with any entry point lands focus on a non-input control
                    // and the first Escape closes it (a stale UIA focus request is dropped once
                    // the modal replaces the base tree).
                    ui.label_secondary("Grid and crosshair");
                    ui.tooltip("Draw horizontal price and vertical time grid lines", |ui| {
                        ui.toggle(ids::chart_settings_grid(), chart.show_grid, "Show grid");
                    });
                    color_row(ui, data, &base_theme, ChartColorField::Grid);
                    ui.tooltip("Draw crosshair lines and axis tags on hover", |ui| {
                        ui.toggle(
                            ids::chart_settings_crosshair(),
                            chart.show_crosshair,
                            "Show crosshair",
                        );
                    });
                    color_row(ui, data, &base_theme, ChartColorField::Crosshair);

                    ui.label_secondary("Candles");
                    for field in [
                        ChartColorField::BodyUp,
                        ChartColorField::BodyDown,
                        ChartColorField::BorderUp,
                        ChartColorField::BorderDown,
                        ChartColorField::WickUp,
                        ChartColorField::WickDown,
                    ] {
                        color_row(ui, data, &base_theme, field);
                    }

                    ui.label_secondary("Background");
                    ui.row_centered(id("chart_settings.row.bg_mode"), 6.0, |ui| {
                        ui.caption("Background mode");
                        ui.spacer();
                        let labels: Vec<&str> =
                            BackgroundMode::ALL.iter().map(|mode| mode.label()).collect();
                        let selected = BackgroundMode::ALL
                            .iter()
                            .position(|mode| *mode == chart.background_mode)
                            .unwrap_or(0);
                        ui.dropdown_with(
                            ids::chart_settings_bg_mode(),
                            &labels,
                            selected,
                            DropdownOptions::new()
                                .width(132.0)
                                .label("Background mode"),
                        );
                    });
                    color_row(ui, data, &base_theme, ChartColorField::Background);
                    color_row(ui, data, &base_theme, ChartColorField::GradientTop);
                    color_row(ui, data, &base_theme, ChartColorField::GradientBottom);
                });

                ui.column_gap(id("chart_settings.col.right"), 4.0, |ui| {
                    ui.label_secondary("Scales and price line");
                    ui.tooltip("Show the right price scale axis", |ui| {
                        ui.toggle(
                            ids::chart_settings_price_scale(),
                            chart.show_price_scale,
                            "Show price scale",
                        );
                    });
                    ui.tooltip("Show the bottom time scale axis", |ui| {
                        ui.toggle(
                            ids::chart_settings_time_scale(),
                            chart.show_time_scale,
                            "Show time scale",
                        );
                    });
                    color_row(ui, data, &base_theme, ChartColorField::AxisText);
                    ui.tooltip("Show the dashed last-price line, its label and the countdown", |ui| {
                        ui.toggle(
                            ids::chart_settings_price_line(),
                            chart.show_price_line,
                            "Show last-price line",
                        );
                    });
                    color_row(ui, data, &base_theme, ChartColorField::PriceLine);
                    ui.tooltip("Show the candle-close countdown under the last-price label", |ui| {
                        ui.toggle(
                            ids::chart_settings_countdown(),
                            chart.show_countdown,
                            "Show countdown",
                        );
                    });

                    ui.label_secondary("Timezone and status line");
                    ui.row_centered(id("chart_settings.row.timezone"), 6.0, |ui| {
                        ui.caption("Display timezone");
                        ui.spacer();
                        let zones = TimeZone::available();
                        let selected = zones
                            .iter()
                            .position(|zone| *zone == data.settings.timezone)
                            .unwrap_or(0);
                        ui.dropdown_with(
                            ids::chart_settings_timezone(),
                            zones,
                            selected,
                            DropdownOptions::new()
                                .width(170.0)
                                .label("Display timezone"),
                        );
                    });
                    ui.tooltip("Show OHLC and signed change of the hovered or latest bar in the status line", |ui| {
                        ui.toggle(
                            ids::chart_settings_status_ohlc(),
                            chart.show_status_ohlc,
                            "Show status line OHLC",
                        );
                    });

                    ui.label_secondary("Watermark");
                    ui.tooltip("Show the watermark text in the plot background", |ui| {
                        ui.toggle(
                            ids::chart_settings_watermark_visible(),
                            chart.show_watermark,
                            "Show watermark",
                        );
                    });
                    ui.row_centered(id("chart_settings.row.watermark_text"), 6.0, |ui| {
                        ui.caption("Watermark text");
                        ui.spacer();
                        ui.text_input_with(
                            ids::chart_settings_watermark_text(),
                            TextInputOptions::new("OCHART")
                                .label("Watermark text")
                                .width(150.0),
                        );
                    });
                    ui.caption("Single line, at most 40 characters.");
                    color_row(ui, data, &base_theme, ChartColorField::Watermark);
                });
            });

            ui.space(0.0, 2.0);
            ui.row_centered(id("chart_settings.footer"), 8.0, |ui| {
                ui.button(ids::chart_settings_reset(), "Reset defaults");
                ui.styled_text(
                    "Restores theme colours, all switches and timezone (UTC).",
                    TypeToken::Caption,
                    theme.text.muted,
                );
                ui.spacer();
                ui.primary_button(ids::chart_settings_done(), "Done");
            });
        },
    );
}
