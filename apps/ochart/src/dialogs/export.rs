//! Export and import dialog: PNG/CSV/workspace export and workspace import controls.

use super::*;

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

pub(super) fn export_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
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
