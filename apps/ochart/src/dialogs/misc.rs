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
