//! Modal dialogs: Settings, About, Import, Alerts placeholder and workspace recovery details.

use ochart_adapters::{KEYLESS_LOCAL_USE_NOTICE, wave1_adapters};
use ochart_core::civil::TimeZone;
use ochart_ui::painter::paint_icon;
use ochart_ui::{
    BuiltinIcon, DropdownOptions, EmptyStateOptions, ModalOptions, NumericInputOptions,
    TextInputOptions, TypeToken, UiFrame, id,
};

use crate::ids;
use crate::state::{
    APP_NAME, APP_VERSION, AppData, AppThemeKind, Dialog, ImportFormatChoice, ImportPhase,
    ImportSummary,
};

/// Renders the open dialog, when any.
pub(crate) fn build(ui: &mut UiFrame<'_>, data: &AppData) {
    match data.dialog {
        Some(Dialog::Settings) => settings_dialog(ui, data),
        Some(Dialog::About) => about_dialog(ui, data),
        Some(Dialog::Import) => import_dialog(ui, data),
        Some(Dialog::Alerts) => alerts_dialog(ui),
        Some(Dialog::Recovery) => recovery_dialog(ui, data),
        None => {}
    }
}

fn settings_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    ui.modal_with(
        ids::dlg_settings(),
        ModalOptions::new("Settings").width(620.0),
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
            ui.label_secondary("Compute swarm (placeholder for Phase B)");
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

fn about_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    ui.modal_with(
        ids::dlg_about(),
        ModalOptions::new("About OChart").width(560.0),
        |ui| {
            ui.subheading(&format!("{APP_NAME} {APP_VERSION}"));
            ui.label_secondary("Native charting workstation for Windows");
            ui.label(
                "License: GNU AGPL-3.0-only for the application and non-reusable crates; Apache-2.0 for reusable crates.",
            );
            ui.space(0.0, 2.0);
            ui.label_strong("Data and providers");
            ui.caption(KEYLESS_LOCAL_USE_NOTICE);
            ui.label_secondary("Registered adapters (wave 1, keyless public data):");
            let adapters = wave1_adapters();
            if adapters.is_empty() {
                ui.caption("No venue adapters registered.");
            }
            for adapter in adapters {
                let descriptor = adapter.descriptor();
                let line = format!(
                    "{} ({}) - terms snapshot {}",
                    descriptor.display_name(),
                    descriptor.terms_class(),
                    descriptor.terms_snapshot_date()
                );
                let _ = ui.label_ellipsis(&line);
            }
            ui.space(0.0, 4.0);
            ui.caption(&format!(
                "Renderer: {}. Theme: {}.",
                data.backend_name,
                data.settings.theme.label()
            ));
            ui.row_centered(id("about.footer"), 8.0, |ui| {
                ui.button(ids::about_copy(), "Copy diagnostics");
                ui.spacer();
                ui.primary_button(ids::about_close(), "Close");
            });
            let _ = theme;
        },
    );
}

fn import_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    ui.modal_with(
        ids::dlg_import(),
        ModalOptions::new("Import data").width(660.0),
        |ui| {
            let running = matches!(data.import.phase, ImportPhase::Running { .. });
            ui.with_enabled(!running, |ui| {
                ui.label_secondary("File");
                ui.text_input_with(
                    ids::import_path(),
                    TextInputOptions::new("Path to a CSV or JSON OHLCV file")
                        .label("File path")
                        .fill(),
                );
                ui.row_centered(id("import.options.row"), 8.0, |ui| {
                    ui.button(ids::import_browse(), "Browse...");
                    let formats: Vec<&str> =
                        ImportFormatChoice::ALL.iter().map(|f| f.label()).collect();
                    let format_index = ImportFormatChoice::ALL
                        .iter()
                        .position(|f| *f == data.import.format)
                        .unwrap_or(0);
                    ui.dropdown_with(
                        ids::import_format(),
                        &formats,
                        format_index,
                        DropdownOptions::new().width(112.0).label("Format"),
                    );
                    ui.text_input_with(
                        ids::import_dataset(),
                        TextInputOptions::new("Dataset name")
                            .label("Dataset name")
                            .width(180.0),
                    );
                });
            });
            ui.caption(
                "Saves a .ochb dataset in the datasets folder and runs on a background worker.",
            );
            match &data.import.phase {
                ImportPhase::Configure => {
                    ui.space(0.0, 4.0);
                    ui.row_centered(id("import.footer.configure"), 8.0, |ui| {
                        ui.caption("CSV or JSON with time, open, high, low, close and volume.");
                        ui.spacer();
                        ui.button(ids::import_close(), "Cancel");
                        ui.primary_button(ids::import_run(), "Import");
                    });
                }
                ImportPhase::Running { job_id } => {
                    ui.space(0.0, 4.0);
                    ui.row_centered(id("import.footer.running"), 8.0, |ui| {
                        ui.spinner(
                            id("import.spinner"),
                            Some("Importing on a worker thread..."),
                        );
                        ui.spacer();
                        ui.caption(&format!("Job #{job_id}"));
                        ui.button(ids::import_cancel(), "Cancel");
                    });
                }
                ImportPhase::Done(summary) => {
                    ui.space(0.0, 4.0);
                    summary_view(ui, summary, &theme);
                    ui.space(0.0, 4.0);
                    ui.row_centered(id("import.footer.done"), 8.0, |ui| {
                        ui.spacer();
                        ui.button(ids::import_cancel(), "Import more");
                        ui.primary_button(ids::import_close(), "Close");
                    });
                }
            }
        },
    );
}

fn summary_view(ui: &mut UiFrame<'_>, summary: &ImportSummary, theme: &ochart_ui::Theme) {
    if summary.ok {
        let line = format!(
            "{} bars imported into {} ({} rows read, {} duplicates removed, {} skipped)",
            summary.bars,
            summary.dataset,
            summary.rows_read,
            summary.duplicates_removed,
            summary.rows_skipped
        );
        ui.row_centered(id("import.summary.ok"), 8.0, |ui| {
            ui.custom(16.0, 16.0, |p| {
                paint_icon(
                    p,
                    BuiltinIcon::Success,
                    0.0,
                    0.0,
                    16.0,
                    theme.status.success,
                );
            });
            ui.styled_text(&line, TypeToken::BodyStrong, theme.status.success);
        });
        ui.caption(&format!("Saved to {}", summary.saved_path));
        if !summary.skipped_details.is_empty() {
            ui.label_secondary("Skipped rows (first 8):");
            for detail in &summary.skipped_details {
                ui.caption(detail);
            }
        }
    } else {
        let line = summary
            .error
            .clone()
            .unwrap_or_else(|| String::from("Import failed"));
        ui.row_centered(id("import.summary.error"), 8.0, |ui| {
            ui.custom(16.0, 16.0, |p| {
                paint_icon(p, BuiltinIcon::Error, 0.0, 0.0, 16.0, theme.status.danger);
            });
            ui.styled_text(&line, TypeToken::BodyStrong, theme.status.danger);
        });
    }
}

fn alerts_dialog(ui: &mut UiFrame<'_>) {
    ui.modal_with(
        ids::dlg_alerts(),
        ModalOptions::new("Alerts").width(520.0),
        |ui| {
            ui.empty_state(
                id("alerts.placeholder"),
                EmptyStateOptions::new(
                    BuiltinIcon::Bell,
                    "Alerts arrive in the next update",
                    "Bar-close price alerts, notifications and signed webhook delivery are planned for Phase B.",
                ),
            );
            ui.row_centered(id("alerts.footer"), 8.0, |ui| {
                ui.spacer();
                ui.primary_button(ids::alerts_close(), "Close");
            });
        },
    );
}

fn recovery_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    ui.modal_with(
        ids::dlg_recovery(),
        ModalOptions::new("Workspace recovery").width(560.0),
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
                ui.label("OChart repaired or preserved workspace files while opening. Nothing was deleted; corrupt files were kept beside the workspace.");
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
