//! Import dialog: file/format/column mapping options, preview and result summary views.

use super::*;

pub(super) fn import_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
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
