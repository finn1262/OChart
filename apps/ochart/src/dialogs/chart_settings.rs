//! Chart settings dialog: left vertical tab list (Symbol, Status line, Scales and lines,
//! Canvas) with a content panel on the right and a footer with Reset defaults, Cancel and OK.
//!
//! Every edit changes the dialog's live preview (rendered behind the modal immediately) without
//! touching the committed settings: OK commits and persists, Cancel/Esc/X revert to the snapshot
//! taken on open, and Reset defaults resets the preview (Cancel still restores the snapshot).
//! Colour rows open the reusable colour picker (`color_picker.rs`, presets + validated hex +
//! opacity). Only settings honoured by the engine and app are shown.

use super::*;

use crate::chart_settings::{CandlePartToggle, ChartColorField, ChartSettings, format_hex_color};
use ochart_engine::ChartTheme;

/// Small painted swatch preview plus the clickable hex value button that opens the colour
/// picker for `field`.
fn color_controls(
    ui: &mut UiFrame<'_>,
    base_theme: &ChartTheme,
    chart: &ChartSettings,
    field: ChartColorField,
) {
    let theme = ui.theme().clone();
    let resolved = chart.resolved_color(field, base_theme);
    let hex = format_hex_color(resolved);
    let key = field.key();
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
    ui.button(ids::chart_color_button(key), &hex);
}

/// Plain colour row: caption label on the left, swatch and hex button (opens the picker) on the
/// right.
fn color_row(
    ui: &mut UiFrame<'_>,
    base_theme: &ChartTheme,
    chart: &ChartSettings,
    field: ChartColorField,
) {
    let key = field.key();
    ui.row_centered(ids::chart_color_row(key), 8.0, |ui| {
        ui.caption(field.label());
        ui.spacer();
        color_controls(ui, base_theme, chart, field);
    });
}

/// Symbol tab row: visibility checkbox labelled with the field name, swatch and hex button.
fn candle_row(
    ui: &mut UiFrame<'_>,
    base_theme: &ChartTheme,
    chart: &ChartSettings,
    toggle: CandlePartToggle,
) {
    let field = toggle.field();
    let key = field.key();
    let toggle_id = match toggle {
        CandlePartToggle::BodyUp => ids::chart_settings_body_up(),
        CandlePartToggle::BodyDown => ids::chart_settings_body_down(),
        CandlePartToggle::BorderUp => ids::chart_settings_border_up(),
        CandlePartToggle::BorderDown => ids::chart_settings_border_down(),
        CandlePartToggle::WickUp => ids::chart_settings_wick_up(),
        CandlePartToggle::WickDown => ids::chart_settings_wick_down(),
    };
    ui.row_centered(ids::chart_color_row(key), 8.0, |ui| {
        ui.checkbox(toggle_id, toggle.get(chart), toggle.label());
        ui.spacer();
        color_controls(ui, base_theme, chart, field);
    });
}

fn symbol_tab(ui: &mut UiFrame<'_>, base_theme: &ChartTheme, chart: &ChartSettings) {
    ui.label_secondary("Candles");
    ui.caption(
        "Each candle part has its own colour and visibility switch. Doji bars use the neutral theme colour and follow the combined up/down switch for their wick and body tick.",
    );
    for toggle in CandlePartToggle::ALL {
        candle_row(ui, base_theme, chart, toggle);
    }
    ui.caption(
        "Hiding a body removes its rectangle (fill and outline); hiding a border removes only the outline; hiding a wick removes the line.",
    );
}

fn status_line_tab(ui: &mut UiFrame<'_>, data: &AppData, dialog: &ChartDialogState) {
    let chart = &dialog.preview;
    ui.label_secondary("Status line");
    ui.caption("Controls the bottom status strip and the display timezone.");
    ui.tooltip(
        "Show OHLC and signed change of the hovered or latest bar in the status line",
        |ui| {
            ui.toggle(
                ids::chart_settings_status_ohlc(),
                chart.show_status_ohlc,
                "Show status line OHLC and change",
            );
        },
    );
    ui.row_centered(id("chart_settings.row.timezone"), 6.0, |ui| {
        ui.caption("Display timezone");
        ui.spacer();
        let zones = TimeZone::available();
        let selected = zones
            .iter()
            .position(|zone| *zone == dialog.preview_timezone)
            .unwrap_or(0);
        ui.dropdown_with(
            ids::chart_settings_timezone(),
            zones,
            selected,
            DropdownOptions::new()
                .width(190.0)
                .label("Display timezone"),
        );
    });
    ui.caption(
        "The display timezone previews live on the time axis, status clock and hover timestamps; OK stores it with the chart settings. Stored timestamps stay UTC.",
    );
    let _ = data;
}

fn scales_tab(ui: &mut UiFrame<'_>, base_theme: &ChartTheme, chart: &ChartSettings) {
    ui.label_secondary("Scales");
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
    color_row(ui, base_theme, chart, ChartColorField::AxisText);

    ui.label_secondary("Last-price line and crosshair");
    ui.tooltip(
        "Show the dashed last-price line, its label and the countdown",
        |ui| {
            ui.toggle(
                ids::chart_settings_price_line(),
                chart.show_price_line,
                "Show last-price line",
            );
        },
    );
    color_row(ui, base_theme, chart, ChartColorField::PriceLine);
    ui.tooltip(
        "Show the candle-close countdown under the last-price label",
        |ui| {
            ui.toggle(
                ids::chart_settings_countdown(),
                chart.show_countdown,
                "Show countdown",
            );
        },
    );
    ui.caption("The countdown sits beneath the last-price label; hiding the line hides it too.");
    ui.tooltip("Draw crosshair lines and axis tags on hover", |ui| {
        ui.toggle(
            ids::chart_settings_crosshair(),
            chart.show_crosshair,
            "Show crosshair",
        );
    });
    color_row(ui, base_theme, chart, ChartColorField::Crosshair);
}

fn canvas_tab(ui: &mut UiFrame<'_>, base_theme: &ChartTheme, chart: &ChartSettings) {
    ui.label_secondary("Background");
    ui.row_centered(id("chart_settings.row.bg_mode"), 6.0, |ui| {
        ui.caption("Background mode");
        ui.spacer();
        let labels: Vec<&str> = BackgroundMode::ALL
            .iter()
            .map(|mode| mode.label())
            .collect();
        let selected = BackgroundMode::ALL
            .iter()
            .position(|mode| *mode == chart.background_mode)
            .unwrap_or(0);
        ui.dropdown_with(
            ids::chart_settings_bg_mode(),
            &labels,
            selected,
            DropdownOptions::new().width(132.0).label("Background mode"),
        );
    });
    color_row(ui, base_theme, chart, ChartColorField::Background);
    color_row(ui, base_theme, chart, ChartColorField::GradientTop);
    color_row(ui, base_theme, chart, ChartColorField::GradientBottom);
    ui.caption("Solid uses Background; Gradient uses Gradient top and Gradient bottom.");

    ui.label_secondary("Grid");
    ui.tooltip("Draw horizontal price and vertical time grid lines", |ui| {
        ui.toggle(ids::chart_settings_grid(), chart.show_grid, "Show grid");
    });
    color_row(ui, base_theme, chart, ChartColorField::Grid);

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
                .width(160.0),
        );
    });
    ui.caption("Single line, at most 40 characters. The colour picker controls the watermark colour and opacity.");
    color_row(ui, base_theme, chart, ChartColorField::Watermark);
}

pub(super) fn chart_settings_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let base_theme = crate::app::chart_theme(data.settings.theme.chart_kind(), 1.0, true);
    let Some(dialog) = data.chart_dialog.as_ref() else {
        return;
    };
    let tab_labels: Vec<&str> = ChartSettingsTab::ALL
        .iter()
        .map(|tab| tab.label())
        .collect();
    ui.modal_with(
        ids::dlg_chart_settings(),
        ModalOptions::new("Chart settings").width(820.0),
        |ui| {
            ui.row_gap(id("chart_settings.body"), 16.0, |ui| {
                ui.tabs_vertical(ids::chart_settings_tabs(), &tab_labels, dialog.tab.index());
                ui.column_gap(id("chart_settings.content"), 6.0, |ui| match dialog.tab {
                    ChartSettingsTab::Symbol => symbol_tab(ui, &base_theme, &dialog.preview),
                    ChartSettingsTab::StatusLine => status_line_tab(ui, data, dialog),
                    ChartSettingsTab::ScalesAndLines => {
                        scales_tab(ui, &base_theme, &dialog.preview);
                    }
                    ChartSettingsTab::Canvas => canvas_tab(ui, &base_theme, &dialog.preview),
                });
            });
            ui.space(0.0, 2.0);
            ui.row_centered(id("chart_settings.footer"), 8.0, |ui| {
                ui.button(ids::chart_settings_reset(), "Reset defaults");
                ui.styled_text(
                    "Previews live behind the dialog; Cancel or Esc reverts.",
                    TypeToken::Caption,
                    theme.text.muted,
                );
                ui.spacer();
                ui.button(ids::chart_settings_cancel(), "Cancel");
                ui.primary_button(ids::chart_settings_ok(), "OK");
            });
        },
    );
    // Built after the main dialog so the colour picker modal sits on top when open.
    super::color_picker::color_picker_dialog(ui, data);
}
