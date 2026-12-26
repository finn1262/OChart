//! Settings dialog: appearance, timezone, input, alerts, compute swarm and export defaults.

use super::*;

pub(super) fn settings_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    ui.modal_with(
        ids::dlg_settings(),
        ModalOptions::new("Settings").width(640.0),
        |ui| {
            ui.label_secondary("Appearance");
            ui.row_centered(id("settings.row.theme"), 8.0, |ui| {
                ui.caption("Theme");
                ui.spacer();
                let themes: Vec<&str> = AppThemeKind::ALL.iter().map(|kind| kind.label()).collect();
                let selected = AppThemeKind::ALL
                    .iter()
                    .position(|kind| *kind == data.settings.theme)
                    .unwrap_or(0);
                ui.dropdown_with(
                    ids::settings_theme(),
                    &themes,
                    selected,
                    DropdownOptions::new().width(176.0).label("Theme"),
                );
            });
            ui.row_centered(id("settings.row.timezone"), 8.0, |ui| {
                ui.caption("Display timezone");
                ui.spacer();
                let zones = TimeZone::available();
                let selected = zones
                    .iter()
                    .position(|zone| *zone == data.settings.timezone)
                    .unwrap_or(0);
                ui.dropdown_with(
                    ids::settings_timezone(),
                    zones,
                    selected,
                    DropdownOptions::new()
                        .width(200.0)
                        .label("Display timezone"),
                );
            });
            ui.row_centered(id("settings.row.chart"), 8.0, |ui| {
                ui.caption(
                    "Chart colours, background, grid, crosshair, scales, countdown, watermark",
                );
                ui.spacer();
                ui.button(ids::settings_chart_settings(), "Chart settings...");
            });
            ui.toggle(
                ids::settings_magnet(),
                data.settings.magnet,
                "Magnet snap (snap to OHLC)",
            );
            ui.toggle(
                ids::settings_reduced_motion(),
                data.settings.reduced_motion,
                "Reduce motion (static spinners)",
            );
            ui.toggle(ids::settings_sound(), data.settings.sound, "Alert sound");
            ui.toggle(
                ids::settings_webhook(),
                data.settings.local_webhook_opt_in,
                "Allow local/private webhook endpoints",
            );
            ui.space(0.0, 2.0);
            ui.label_secondary("Compute swarm");
            ui.row_centered(id("settings.row.workers"), 8.0, |ui| {
                ui.caption("Swarm concurrency (workers)");
                ui.spacer();
                ui.numeric_input_with(
                    ids::settings_swarm_workers(),
                    f64::from(data.settings.swarm_workers),
                    NumericInputOptions::new()
                        .range(1.0, 16.0)
                        .step(1.0)
                        .decimals(0)
                        .width(132.0)
                        .label("Swarm concurrency"),
                );
            });
            ui.row_centered(id("settings.row.budget"), 8.0, |ui| {
                ui.caption("Swarm work budget (units)");
                ui.spacer();
                ui.numeric_input_with(
                    ids::settings_swarm_budget(),
                    data.settings.swarm_budget_units as f64,
                    NumericInputOptions::new()
                        .range(100.0, 1_000_000.0)
                        .step(100.0)
                        .decimals(0)
                        .width(132.0)
                        .label("Swarm work budget"),
                );
            });
            ui.toggle(
                ids::settings_study_swarm(),
                data.settings.study_swarm_enabled,
                "Run studies with the compute swarm",
            );
            ui.space(0.0, 2.0);
            ui.label_secondary("Export defaults");
            ui.toggle(
                ids::settings_export_scale(),
                data.settings.export_scale_2x,
                "PNG export at 2x resolution",
            );
            ui.toggle(
                ids::settings_export_drawings(),
                data.settings.export_include_drawings,
                "PNG export includes drawings",
            );
            ui.space(0.0, 4.0);
            ui.row_centered(id("settings.footer"), 8.0, |ui| {
                ui.styled_text(
                    "Changes apply immediately and save to the workspace.",
                    TypeToken::Caption,
                    theme.text.muted,
                );
                ui.spacer();
                ui.primary_button(ids::settings_done(), "Done");
            });
        },
    );
}
