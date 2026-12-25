//! Modal dialogs: Settings, About, Import, Alerts placeholder, recovery details, Studies panel,
//! study settings editor, compute diagnostics, Export/Import and drawing text editor.

use ochart_adapters::{KEYLESS_LOCAL_USE_NOTICE, wave1_adapters};
use ochart_core::civil::TimeZone;
use ochart_sdk::{InputSpec, InputValue, PlotPlacement};
use ochart_ui::painter::paint_icon;
use ochart_ui::{
    BuiltinIcon, DropdownOptions, EmptyStateOptions, ModalOptions, NumericInputOptions,
    TextInputOptions, TypeToken, UiFrame, id,
};

use crate::ids;
use crate::state::{
    APP_NAME, APP_VERSION, AppData, AppThemeKind, BUILTIN_STUDIES, COLUMN_MAP_FIELDS, Dialog,
    DuplicatePolicyChoice, ImportFormatChoice, ImportPhase, ImportPreview, ImportPreviewState,
    ImportSummary, SwarmCompareState, TimestampUnitChoice,
};
use crate::studies;

/// Renders the open dialog, when any.
pub(crate) fn build(ui: &mut UiFrame<'_>, data: &AppData) {
    match data.dialog {
        Some(Dialog::Settings) => settings_dialog(ui, data),
        Some(Dialog::About) => about_dialog(ui, data),
        Some(Dialog::Import) => import_dialog(ui, data),
        Some(Dialog::Alerts) => alerts_dialog(ui),
        Some(Dialog::Recovery) => recovery_dialog(ui, data),
        Some(Dialog::Studies) => studies_dialog(ui, data),
        Some(Dialog::StudySettings) => study_settings_dialog(ui, data),
        Some(Dialog::Diagnostics) => diagnostics_dialog(ui, data),
        Some(Dialog::Export) => export_dialog(ui, data),
        Some(Dialog::DrawingText) => drawing_text_dialog(ui, data),
        Some(Dialog::WorkspaceImportConfirm) => workspace_import_confirm_dialog(ui, data),
        None => {}
    }
}

fn settings_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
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
                "Renderer: {}. Theme: {}. Crash logs stay local in the app data logs folder.",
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
        ModalOptions::new("Import data").width(740.0),
        |ui| {
            let running = matches!(data.import.phase, ImportPhase::Running { .. });
            let done = matches!(data.import.phase, ImportPhase::Done(_));
            let editable = !running && !done;
            ui.with_enabled(editable, |ui| {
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
                        DropdownOptions::new().width(100.0).label("Format"),
                    );
                    let units: Vec<&str> =
                        TimestampUnitChoice::ALL.iter().map(|u| u.label()).collect();
                    let unit_index = TimestampUnitChoice::ALL
                        .iter()
                        .position(|u| *u == data.import.timestamp_unit)
                        .unwrap_or(0);
                    ui.dropdown_with(
                        ids::import_unit(),
                        &units,
                        unit_index,
                        DropdownOptions::new().width(165.0).label("Timestamp unit"),
                    );
                    let policies: Vec<&str> =
                        DuplicatePolicyChoice::ALL.iter().map(|p| p.label()).collect();
                    let policy_index = DuplicatePolicyChoice::ALL
                        .iter()
                        .position(|p| *p == data.import.duplicate_policy)
                        .unwrap_or(0);
                    ui.dropdown_with(
                        ids::import_dup_policy(),
                        &policies,
                        policy_index,
                        DropdownOptions::new().width(165.0).label("Duplicate timestamps"),
                    );
                    ui.text_input_with(
                        ids::import_dataset(),
                        TextInputOptions::new("Dataset name")
                            .label("Dataset name")
                            .width(150.0),
                    );
                });
                ui.caption("Column mapping (optional; leave all six blank for alias auto-detection):");
                const MAP_LABELS: [&str; 6] = [
                    "time column",
                    "open column",
                    "high column",
                    "low column",
                    "close column",
                    "volume column",
                ];
                ui.row_centered(id("import.map.row"), 6.0, |ui| {
                    for (index, field) in COLUMN_MAP_FIELDS.iter().enumerate() {
                        ui.text_input_with(
                            ids::import_map_field(index),
                            TextInputOptions::new(field)
                                .label(MAP_LABELS[index])
                                .width(106.0),
                        );
                    }
                });
            });
            ui.caption(
                "Runs on a background worker; saves a .ochb dataset under the datasets folder.",
            );
            match &data.import.phase {
                ImportPhase::Configure | ImportPhase::Running { .. } => {
                    ui.space(0.0, 2.0);
                    ui.row_centered(id("import.preview.row"), 8.0, |ui| {
                        ui.with_enabled(!running, |ui| {
                            ui.button(ids::import_preview(), "Preview");
                        });
                        ui.caption("Parse the file, show the first valid rows and the validation report (nothing is saved).");
                    });
                    match &data.import.preview {
                        ImportPreviewState::Idle => {}
                        ImportPreviewState::Running { job_id } => {
                            ui.row_centered(id("import.preview.running"), 8.0, |ui| {
                                ui.spinner(
                                    id("import.preview.spinner"),
                                    Some("Previewing on a worker thread..."),
                                );
                                ui.caption(&format!("Job #{job_id}"));
                            });
                        }
                        ImportPreviewState::Failed(error) => {
                            ui.styled_text(
                                &format!("Preview failed: {error}"),
                                TypeToken::Caption,
                                theme.status.danger,
                            );
                        }
                        ImportPreviewState::Done(preview) => preview_view(ui, preview, &theme),
                    }
                }
                ImportPhase::Done(_) => {}
            }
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
                        ui.button(ids::import_cancel(), "Import more");
                        if summary.ok {
                            ui.button(ids::import_open(), "Open in active pane");
                        }
                        ui.spacer();
                        ui.primary_button(ids::import_close(), "Close");
                    });
                }
            }
        },
    );
}

fn preview_view(ui: &mut UiFrame<'_>, preview: &ImportPreview, theme: &ochart_ui::Theme) {
    let unit = &preview.detected_unit;
    let line = format!(
        "Rows read {}, accepted {}, duplicates removed {}, skipped {} - timestamp: {unit}, columns: {}",
        preview.rows_read,
        preview.rows_accepted,
        preview.duplicates_removed,
        preview.rows_skipped,
        if preview.headers.is_empty() {
            String::from("(none)")
        } else {
            preview.headers.join(", ")
        }
    );
    ui.caption(&line);
    if preview.rows.is_empty() {
        ui.styled_text(
            "No valid rows found with the current options.",
            TypeToken::Caption,
            theme.status.warning,
        );
    } else {
        ui.caption("First valid rows (time UTC ms | O | H | L | C | V):");
        for bar in &preview.rows {
            let row = format!(
                "{}  {:.4}  {:.4}  {:.4}  {:.4}  {:.4}",
                bar.time(),
                bar.open(),
                bar.high(),
                bar.low(),
                bar.close(),
                bar.volume()
            );
            ui.mono(&row);
        }
    }
    for detail in &preview.skipped_details {
        ui.caption(detail);
    }
}

fn summary_view(ui: &mut UiFrame<'_>, summary: &ImportSummary, theme: &ochart_ui::Theme) {
    if summary.ok {
        let line = format!(
            "{} bars imported into {} ({} rows read, {} accepted, {} duplicates removed, {} skipped)",
            summary.bars,
            summary.dataset,
            summary.rows_read,
            summary.rows_accepted,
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
        ui.caption(&format!(
            "Timestamp: {}. Saved to {}",
            summary.detected_unit, summary.saved_path
        ));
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

fn studies_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let pane_index = data.active_index();
    let pane = &data.panes[pane_index];
    let studies_list = &pane.studies;
    ui.modal_with(
        ids::dlg_studies(),
        ModalOptions::new("Studies").width(760.0),
        |ui| {
            ui.row_centered(id("studies.header.row"), 8.0, |ui| {
                ui.label_secondary(&format!(
                    "Active pane: {} ({})",
                    pane.config.display_key(),
                    studies::studies_summary(pane)
                ));
            });
            ui.row_centered(id("studies.add.row"), 8.0, |ui| {
                let labels: Vec<&str> = BUILTIN_STUDIES.iter().map(|(_, label, _)| *label).collect();
                let selected = data.studies_panel_add.min(labels.len().saturating_sub(1));
                ui.dropdown_with(
                    ids::studies_add_dropdown(),
                    &labels,
                    selected,
                    DropdownOptions::new().width(220.0).label("Study to add"),
                );
                ui.button(ids::studies_add(), "Add");
                ui.spacer();
                ui.button(ids::studies_diag(), "Diagnostics...");
            });
            ui.caption("Built-in studies compute on a background worker; loading studies never show old values.");
            if studies_list.is_empty() {
                ui.empty_state(
                    id("studies.empty"),
                    EmptyStateOptions::new(
                        BuiltinIcon::List,
                        "No studies on this pane",
                        "Pick a built-in study above and press Add, or choose one from the top-bar Indicator menu.",
                    ),
                );
            } else {
                ui.column(id("studies.list"), |ui| {
                    for (index, study) in studies_list.iter().enumerate() {
                        let placement = data
                            .catalog
                            .get(&study.indicator_id)
                            .and_then(|definition| definition.descriptor().plots().first().cloned())
                            .map(|plot| match plot.placement() {
                                PlotPlacement::Overlay => "Overlay",
                                PlotPlacement::OwnPane => "Own pane",
                            })
                            .unwrap_or("Overlay");
                        let (status_text, status_color) = match &study.status {
                            studies::StudyStatus::Ready => ("ready", theme.status.success),
                            studies::StudyStatus::Loading => ("calculating...", theme.status.info),
                            studies::StudyStatus::Error(_) => ("error", theme.status.danger),
                        };
                        ui.frame_box(
                            id(&format!("studies.row.{index}")),
                            ochart_ui::FrameStyle::new()
                                .fill(theme.surfaces.panel)
                                .border(1.0, theme.borders.default)
                                .padding(ochart_ui::Insets::symmetric(8.0, 3.0))
                                .gap(2.0),
                            |ui| {
                                ui.row_centered(
                                    id(&format!("studies.row.{index}.row")),
                                    6.0,
                                    |ui| {
                                        ui.label_strong(&study.name);
                                        ui.caption(placement);
                                        ui.tooltip(&study.status.label(), |ui| {
                                            ui.styled_text(
                                                status_text,
                                                TypeToken::Caption,
                                                status_color,
                                            );
                                        });
                                        ui.spacer();
                                        ui.with_enabled(index > 0, |ui| {
                                            ui.button(ids::studies_row_up(index), "Up");
                                        });
                                        ui.with_enabled(index + 1 < studies_list.len(), |ui| {
                                            ui.button(ids::studies_row_down(index), "Down");
                                        });
                                        ui.button(ids::studies_row_settings(index), "Settings");
                                        ui.button(ids::studies_row_remove(index), "Remove");
                                    },
                                );
                            },
                        );
                    }
                });
            }
            ui.space(0.0, 4.0);
            ui.row_centered(id("studies.footer"), 8.0, |ui| {
                ui.caption("Add, remove, reorder and settings changes are undoable with Ctrl+Z.");
                ui.spacer();
                ui.primary_button(ids::studies_done(), "Done");
            });
        },
    );
}

fn study_settings_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let Some(editor) = data.study_editor.as_ref() else {
        return;
    };
    let Some(descriptor) = data
        .catalog
        .get(&editor.indicator_id)
        .map(|definition| definition.descriptor().clone())
    else {
        return;
    };
    ui.modal_with(
        ids::dlg_study_settings(),
        ModalOptions::new("Study settings").width(580.0),
        |ui| {
            ui.subheading(&format!("{} ({})", descriptor.name(), editor.instance_id));
            ui.caption(descriptor.description());
            ui.space(0.0, 2.0);
            for spec in descriptor.inputs() {
                input_row(ui, spec, editor, &theme);
            }
            let draft = editor.draft_settings();
            ui.caption(&format!("Draft: {}", studies::summary_of_settings(&draft)));
            if let Some(error) = &editor.error {
                ui.styled_text(
                    &format!("Invalid settings: {error}"),
                    TypeToken::Caption,
                    theme.status.danger,
                );
            }
            ui.space(0.0, 4.0);
            ui.row_centered(id("study.editor.footer"), 8.0, |ui| {
                ui.button(ids::study_editor_reset(), "Reset to defaults");
                ui.spacer();
                ui.button(ids::study_editor_cancel(), "Cancel");
                ui.primary_button(ids::study_editor_apply(), "Apply");
            });
        },
    );
}

fn input_row(
    ui: &mut UiFrame<'_>,
    spec: &InputSpec,
    editor: &studies::StudyEditorState,
    theme: &ochart_ui::Theme,
) {
    let widget_id = ids::study_editor_input(spec.id());
    let current = editor
        .draft
        .get(spec.id())
        .cloned()
        .unwrap_or_else(|| spec.default_value().clone());
    ui.row_centered(id(&format!("study.editor.row.{}", spec.id())), 8.0, |ui| {
        ui.caption(spec.label());
        if let Some(min) = spec.min() {
            ui.styled_text(&format!("min {min}"), TypeToken::Caption, theme.text.muted);
        }
        if let Some(max) = spec.max() {
            ui.styled_text(&format!("max {max}"), TypeToken::Caption, theme.text.muted);
        }
        ui.spacer();
        match spec.default_value() {
            InputValue::Int(_) => {
                let (min, max, step, _) = studies::numeric_input_bounds(spec);
                let value = match current {
                    InputValue::Int(number) => number as f64,
                    _ => 0.0,
                };
                ui.numeric_input_with(
                    widget_id,
                    value,
                    NumericInputOptions::new()
                        .range(min, max)
                        .step(step)
                        .decimals(0)
                        .width(140.0)
                        .label(spec.label()),
                );
            }
            InputValue::Float(_) => {
                let (min, max, step, decimals) = studies::numeric_input_bounds(spec);
                let value = match current {
                    InputValue::Float(number) => number,
                    _ => 0.0,
                };
                ui.numeric_input_with(
                    widget_id,
                    value,
                    NumericInputOptions::new()
                        .range(min, max)
                        .step(step)
                        .decimals(decimals)
                        .width(140.0)
                        .label(spec.label()),
                );
            }
            InputValue::Bool(_) => {
                let checked = matches!(current, InputValue::Bool(true));
                ui.toggle(widget_id, checked, spec.label());
            }
            InputValue::Choice(_) => {
                let choices: Vec<&str> = spec.choices().iter().map(String::as_str).collect();
                let current_choice = match &current {
                    InputValue::Choice(choice) => choice.as_str(),
                    _ => "",
                };
                let selected = choices
                    .iter()
                    .position(|choice| *choice == current_choice)
                    .unwrap_or(0);
                ui.dropdown_with(
                    widget_id,
                    &choices,
                    selected,
                    DropdownOptions::new().width(180.0).label(spec.label()),
                );
            }
        }
    });
}

fn diagnostics_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    ui.modal_with(
        ids::dlg_diagnostics(),
        ModalOptions::new("Compute diagnostics").width(820.0),
        |ui| {
            ui.toggle(
                ids::diagnostics_swarm_toggle(),
                data.settings.study_swarm_enabled,
                "Run studies through the compute swarm",
            );
            let mode = if data.settings.study_swarm_enabled {
                format!(
                    "Execution mode: ComputeSwarm ({} workers, {} work units) in ochart_indicators.",
                    data.settings.swarm_workers, data.settings.swarm_budget_units
                )
            } else {
                String::from(
                    "Execution mode: incremental IndicatorRuntime on the study worker thread.",
                )
            };
            ui.caption(&mode);
            ui.space(0.0, 2.0);
            ui.label_secondary("Last swarm run");
            match &data.swarm_last {
                None => {
                    ui.caption("No compute swarm run yet. Enable the swarm or run a comparison below.");
                }
                Some(info) => {
                    ui.caption(&format!(
                        "Studies: {} - workers: {} - budget: {} units - elapsed: {} ms - total cost: {} units - fallback to single: {}",
                        info.items,
                        info.workers,
                        info.budget_units,
                        info.elapsed_ms,
                        info.total_cost_units,
                        if info.fallback_to_single { "yes" } else { "no" }
                    ));
                    if !info.skipped_items.is_empty() {
                        ui.styled_text(
                            &format!("Skipped item ids (budget exhausted): {:?}", info.skipped_items),
                            TypeToken::Caption,
                            theme.status.warning,
                        );
                    }
                    ui.column_gap(id("diagnostics.logs"), 2.0, |ui| {
                        for (index, entry) in info.logs.iter().take(5).enumerate() {
                            let role = match entry.role() {
                                ochart_indicators::AgentRole::Producer => "producer",
                                ochart_indicators::AgentRole::Reviewer => "reviewer",
                            };
                            let line = format!(
                                "#{index} [{role}] {} | {} | {} ms | {} units | x{} | {}",
                                entry.agent_id(),
                                entry.task(),
                                entry.duration_ms(),
                                entry.cost_units(),
                                entry.attempts(),
                                entry.outcome()
                            );
                            let _ = ui.label_ellipsis(&line);
                        }
                    });
                }
            }
            ui.space(0.0, 4.0);
            ui.label_secondary("Swarm vs single comparison (active pane studies + bars)");
            ui.caption("Runs the same studies through ComputeSwarm and ComputeSwarm::run_single on the study worker and compares outputs within 1e-9.");
            ui.row_centered(id("diagnostics.compare.row"), 8.0, |ui| {
                ui.button(ids::diagnostics_compare(), "Run comparison");
                if let Some(SwarmCompareState::Running { request_id }) = &data.swarm_compare {
                    ui.spinner(
                        id("diagnostics.compare.spinner"),
                        Some("Comparing on a worker thread..."),
                    );
                    ui.caption(&format!("Job #{request_id}"));
                }
            });
            if let Some(error) = &data.swarm_compare_error {
                ui.styled_text(
                    &format!("Comparison could not run: {error}"),
                    TypeToken::Caption,
                    theme.status.danger,
                );
            }
            if let Some(result) = &data.swarm_compare_result {
                let _ = ui.label_ellipsis(&format!(
                    "Comparison: {} studies on {} bars - swarm {} ms ({} units) vs single {} ms ({} units)",
                    result.items,
                    result.bars,
                    result.swarm_elapsed_ms,
                    result.swarm_cost_units,
                    result.single_elapsed_ms,
                    result.single_cost_units
                ));
                let _ = ui.label_ellipsis(&format!(
                    "Equal within tolerance: {} - {}",
                    if result.equal { "yes" } else { "no" },
                    result.detail
                ));
                for (index, entry) in result.logs.iter().take(4).enumerate() {
                    let role = match entry.role() {
                        ochart_indicators::AgentRole::Producer => "producer",
                        ochart_indicators::AgentRole::Reviewer => "reviewer",
                    };
                    let line = format!(
                        "  #{index} [{role}] {} | {} ms | {} units | {}",
                        entry.agent_id(),
                        entry.duration_ms(),
                        entry.cost_units(),
                        entry.outcome()
                    );
                    let _ = ui.label_ellipsis(&line);
                }
            }
            ui.space(0.0, 4.0);
            ui.row_centered(id("diagnostics.footer"), 8.0, |ui| {
                ui.spacer();
                ui.primary_button(ids::diagnostics_close(), "Close");
            });
        },
    );
}

fn export_status(
    ui: &mut UiFrame<'_>,
    kind: &crate::export::ExportJobState,
    theme: &ochart_ui::Theme,
) {
    let color = match kind {
        crate::export::ExportJobState::Idle => theme.text.muted,
        crate::export::ExportJobState::Running { .. } => theme.status.info,
        crate::export::ExportJobState::Done(_) => theme.status.success,
        crate::export::ExportJobState::Failed(_) => theme.status.danger,
    };
    ui.styled_text(&kind.label(), TypeToken::Caption, color);
}

fn export_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    ui.modal_with(
        ids::dlg_export(),
        ModalOptions::new("Export and import").width(820.0),
        |ui| {
            ui.label_secondary("PNG image (active pane)");
            ui.row_centered(id("export.png.row"), 6.0, |ui| {
                ui.text_input_with(
                    ids::export_png_path(),
                    TextInputOptions::new("C:\\exports\\pane.png")
                        .label("PNG output path")
                        .width(400.0),
                );
                ui.button(ids::export_png_browse(), "Browse...");
            });
            ui.row_centered(id("export.png.options"), 8.0, |ui| {
                ui.toggle(
                    ids::export_png_scale2x(),
                    data.settings.export_scale_2x,
                    "2x resolution",
                );
                ui.toggle(
                    ids::export_png_drawings(),
                    data.settings.export_include_drawings,
                    "Include drawings",
                );
                ui.spacer();
                ui.button(ids::export_png_run(), "Export PNG");
            });
            export_status(ui, &data.export.png, &theme);
            ui.space(0.0, 3.0);
            ui.label_secondary("CSV data (active pane bars + study values)");
            ui.row_centered(id("export.csv.row"), 6.0, |ui| {
                ui.text_input_with(
                    ids::export_csv_path(),
                    TextInputOptions::new("C:\\exports\\bars.csv")
                        .label("CSV output path")
                        .width(400.0),
                );
                ui.button(ids::export_csv_browse(), "Browse...");
                ui.button(ids::export_csv_run(), "Export CSV");
            });
            export_status(ui, &data.export.csv, &theme);
            ui.space(0.0, 3.0);
            ui.label_secondary("Workspace JSON export");
            ui.row_centered(id("export.ws.row"), 6.0, |ui| {
                ui.text_input_with(
                    ids::export_ws_path(),
                    TextInputOptions::new("C:\\exports\\workspace.json")
                        .label("Workspace export path")
                        .width(400.0),
                );
                ui.button(ids::export_ws_browse(), "Browse...");
                ui.button(ids::export_ws_run(), "Export workspace");
            });
            export_status(ui, &data.export.workspace_export, &theme);
            ui.space(0.0, 3.0);
            ui.label_secondary("Workspace JSON import (Replace or Merge with confirmation)");
            ui.row_centered(id("export.import.row"), 6.0, |ui| {
                ui.text_input_with(
                    ids::export_import_path(),
                    TextInputOptions::new("C:\\exports\\workspace.json")
                        .label("Workspace import path")
                        .width(400.0),
                );
                ui.button(ids::export_import_browse(), "Browse...");
                let modes: Vec<&str> =
                    crate::export::WorkspaceImportMode::ALL.iter().map(|mode| mode.label()).collect();
                let selected = crate::export::WorkspaceImportMode::ALL
                    .iter()
                    .position(|mode| *mode == data.export.import_mode)
                    .unwrap_or(0);
                ui.dropdown_with(
                    ids::export_import_mode(),
                    &modes,
                    selected,
                    DropdownOptions::new().width(110.0).label("Import mode"),
                );
                ui.button(ids::export_import_run(), "Import workspace...");
            });
            export_status(ui, &data.export.workspace_import, &theme);
            ui.caption("Exports render, encode and write on background workers. Imported workspaces are validated and migrated by ochart-storage before you confirm.");
            ui.space(0.0, 4.0);
            ui.row_centered(id("export.footer"), 8.0, |ui| {
                ui.caption("Exported workspace files never contain webhook secrets.");
                ui.spacer();
                ui.primary_button(ids::export_close(), "Close");
            });
        },
    );
}

fn workspace_import_confirm_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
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

fn drawing_text_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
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
                    "Bar-close price alerts, notifications and signed webhook delivery are planned for the next Phase B2 update.",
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
