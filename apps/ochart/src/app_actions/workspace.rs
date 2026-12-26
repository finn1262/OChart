//! Import and export operations and workspace export/import confirmation for the active pane.

use super::*;

impl App {
    pub(crate) fn browse_import_file(&mut self) {
        let picked = self
            .platform
            .as_mut()
            .and_then(|platform| platform.pick_import_file());
        if let Some(path) = picked {
            self.data.import.path = path;
            self.reset_import_preview();
            self.ui.set_text(ids::import_path(), &self.data.import.path);
        } else if self.platform.is_none() {
            self.push_toast(
                StatusKind::Info,
                "File picker unavailable",
                "Type a file path, or run the desktop window for the native dialog.",
                None,
            );
        }
    }

    pub(super) fn browse_save_file(
        &mut self,
        kind: SaveFileKind,
        default_name: &str,
        target: &mut ExportTarget,
    ) -> Option<String> {
        let picked = self
            .platform
            .as_mut()
            .and_then(|platform| platform.pick_save_file(kind, default_name));
        if picked.is_none() && self.platform.is_none() {
            self.push_toast(
                StatusKind::Info,
                "Save dialog unavailable",
                "Type an output path, or run the desktop window for the native dialog.",
                None,
            );
        }
        let _ = target;
        picked
    }

    pub(super) fn browse_workspace_file(&mut self) -> Option<String> {
        let picked = self
            .platform
            .as_mut()
            .and_then(|platform| platform.pick_workspace_file());
        if picked.is_none() && self.platform.is_none() {
            self.push_toast(
                StatusKind::Info,
                "File picker unavailable",
                "Type a workspace JSON path, or run the desktop window for the native dialog.",
                None,
            );
        }
        picked
    }

    pub(crate) fn import_options_from_dialog(&self) -> Result<ImportOptions, String> {
        let dialog = &self.data.import;
        let mut options = ImportOptions::default()
            .with_format(dialog.format.to_format())
            .with_timestamp_unit(dialog.timestamp_unit.to_unit())
            .with_duplicate_policy(dialog.duplicate_policy.to_policy());
        if dialog.has_partial_column_map() {
            if !dialog.has_full_column_map() {
                return Err(String::from(
                    "Column mapping needs all six fields (time, open, high, low, close, volume) or all empty for auto-detection.",
                ));
            }
            let map = &dialog.column_map;
            options = options.with_column_map(ColumnMap::new(
                map[0].trim(),
                map[1].trim(),
                map[2].trim(),
                map[3].trim(),
                map[4].trim(),
                map[5].trim(),
            ));
        }
        Ok(options)
    }

    pub(crate) fn start_import(&mut self, _now_ms: i64) {
        if self.data.dialog != Some(Dialog::Import) {
            return;
        }
        if !matches!(self.data.import.phase, ImportPhase::Configure) {
            return;
        }
        let path = trimmed_name(&self.data.import.path);
        if path.is_empty() {
            self.push_error_toast("Import", "Enter a file path or pick a file first.");
            return;
        }
        let mut dataset = trimmed_name(&self.data.import.dataset_name);
        if dataset.is_empty() {
            dataset = String::from("imported_1m");
        }
        let options = match self.import_options_from_dialog() {
            Ok(options) => options,
            Err(message) => {
                self.push_error_toast("Import", message);
                return;
            }
        };
        let job_id = self.data.import_next_id.max(1);
        self.data.import_next_id = job_id.wrapping_add(1);
        let cancel = ochart_data::CancelToken::new();
        self.data.import_cancel = Some(cancel.clone());
        self.data.import.phase = ImportPhase::Running { job_id };
        let sent = self.feed.request_import(
            job_id,
            PathBuf::from(path),
            options,
            dataset,
            self.data.dirs.datasets_dir.clone(),
            cancel,
        );
        if !sent {
            self.data.import.phase = ImportPhase::Configure;
            self.data.import_cancel = None;
            self.push_error_toast("Import", "The background data worker is not running.");
        }
        self.data.pending_jobs = self.feed.pending_jobs();
    }

    pub(crate) fn start_import_preview(&mut self) {
        if self.data.dialog != Some(Dialog::Import) {
            return;
        }
        let path = trimmed_name(&self.data.import.path);
        if path.is_empty() {
            self.data.import.preview =
                ImportPreviewState::Failed(String::from("Enter a file path first."));
            return;
        }
        let options = match self.import_options_from_dialog() {
            Ok(options) => options,
            Err(message) => {
                self.data.import.preview = ImportPreviewState::Failed(message);
                return;
            }
        };
        let job_id = self.data.import_next_id.max(1);
        self.data.import_next_id = job_id.wrapping_add(1);
        self.data.import.preview = ImportPreviewState::Running { job_id };
        if !self
            .feed
            .request_import_preview(job_id, PathBuf::from(path), options)
        {
            self.data.import.preview =
                ImportPreviewState::Failed(String::from("The data worker is not running."));
        }
        self.data.pending_jobs = self.feed.pending_jobs();
    }

    pub(crate) fn open_last_import_dataset(&mut self) {
        let Some(summary) = self.data.last_import.clone() else {
            self.push_error_toast("Open dataset", "No imported dataset is available yet.");
            return;
        };
        if !summary.ok {
            self.push_error_toast("Open dataset", "The last import did not save a dataset.");
            return;
        }
        self.open_dataset_in_active_pane(&summary.dataset);
    }

    /// Loads an imported `.ochb` dataset on the data worker and shows it in the active pane.
    pub fn open_dataset_in_active_pane(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() || name.len() > 64 {
            self.push_error_toast("Open dataset", "Dataset names must be 1-64 characters.");
            return false;
        }
        let pane_index = self.data.active_index();
        if self.block_replay_pane_reset(pane_index, "Opening a dataset") {
            return false;
        }
        let before = self.capture_edit();
        self.data.panes[pane_index].config = PaneConfig::dataset(name, Timeframe::M1);
        self.reset_pane_runtime(pane_index);
        if pane_index < self.data.visible_panes() {
            self.request_pane_history(pane_index);
        }
        self.data.feed_state = FeedState::Offline;
        self.record_edit("Open dataset", before);
        self.push_toast(
            StatusKind::Info,
            "Opening dataset",
            format!(
                "Loading dataset '{name}' on the background worker (source: DATASET, offline)."
            ),
            None,
        );
        if self.data.dialog == Some(Dialog::Import) {
            self.data.dialog = None;
            self.data.import.phase = ImportPhase::Configure;
        }
        true
    }

    pub(crate) fn start_png_export(&mut self) {
        let path = trimmed_name(&self.data.export.png_path);
        if path.is_empty() {
            self.data.export.png =
                ExportJobState::Failed(String::from("Enter an output PNG path first."));
            if self.data.dialog != Some(Dialog::Export) {
                self.open_dialog(Dialog::Export);
            }
            return;
        }
        let scale = if self.data.settings.export_scale_2x {
            2
        } else {
            1
        };
        let include_drawings = self.data.settings.export_include_drawings;
        let pane_index = self.data.active_index();
        let pane = &self.data.panes[pane_index];
        let built = export::build_pane_png_display(
            &pane.chart,
            pane.chart_rect,
            self.data.viewport.dpi_scale,
            self.data.settings.theme.chart_kind(),
            &self.data.settings.timezone,
            self.data.settings.magnet,
            scale,
            include_drawings,
        );
        match built {
            Err(message) => {
                self.data.export.png = ExportJobState::Failed(message.clone());
                self.push_error_toast("PNG export failed", message);
            }
            Ok((width, height, clear, list)) => {
                let job_id = self.data.export.next_id();
                let target = PathBuf::from(path);
                let sent = self.export_mgr.submit(ExportRequest::Png {
                    job_id,
                    path: target.clone(),
                    width,
                    height,
                    clear,
                    list,
                });
                if sent {
                    self.data.export.png = ExportJobState::Running { job_id };
                    self.data
                        .export_request_ids
                        .insert(job_id, ExportRequestKind::Png);
                } else {
                    self.data.export.png =
                        ExportJobState::Failed(String::from("The export worker is not running."));
                }
            }
        }
    }

    pub(crate) fn start_csv_export(&mut self) {
        let path = trimmed_name(&self.data.export.csv_path);
        if path.is_empty() {
            self.data.export.csv =
                ExportJobState::Failed(String::from("Enter an output CSV path first."));
            if self.data.dialog != Some(Dialog::Export) {
                self.open_dialog(Dialog::Export);
            }
            return;
        }
        let pane_index = self.data.active_index();
        let pane = &self.data.panes[pane_index];
        if !pane.is_loaded() || pane.bars.is_empty() {
            self.data.export.csv = ExportJobState::Failed(String::from(
                "The active pane has no loaded bars to export.",
            ));
            return;
        }
        let csv = export::build_pane_csv(pane, &self.data.catalog);
        let job_id = self.data.export.next_id();
        let sent = self.export_mgr.submit(ExportRequest::WriteBytes {
            job_id,
            path: PathBuf::from(path),
            bytes: csv.into_bytes(),
        });
        if sent {
            self.data.export.csv = ExportJobState::Running { job_id };
            self.data
                .export_request_ids
                .insert(job_id, ExportRequestKind::Csv);
        } else {
            self.data.export.csv =
                ExportJobState::Failed(String::from("The export worker is not running."));
        }
    }

    pub(crate) fn start_workspace_export(&mut self) {
        let path = trimmed_name(&self.data.export.workspace_path);
        if path.is_empty() {
            self.data.export.workspace_export =
                ExportJobState::Failed(String::from("Enter an output workspace JSON path first."));
            if self.data.dialog != Some(Dialog::Export) {
                self.open_dialog(Dialog::Export);
            }
            return;
        }
        let job_id = self.data.export.next_id();
        let doc = self.build_document();
        if self.persist.export(job_id, doc, PathBuf::from(path)) {
            self.data.export.workspace_export = ExportJobState::Running { job_id };
            self.data
                .export_request_ids
                .insert(job_id, ExportRequestKind::WorkspaceExport);
        } else {
            self.data.export.workspace_export =
                ExportJobState::Failed(String::from("The persistence worker is not running."));
        }
    }

    pub(crate) fn start_workspace_import(&mut self) {
        if self.data.export.workspace_import.is_running() {
            return;
        }
        let path = trimmed_name(&self.data.export.import_path);
        if path.is_empty() {
            self.data.export.workspace_import =
                ExportJobState::Failed(String::from("Enter a workspace JSON path to import."));
            return;
        }
        let job_id = self.data.export.next_id();
        if self.persist.import(job_id, PathBuf::from(path)) {
            self.data.export.workspace_import = ExportJobState::Running { job_id };
            self.data
                .export_request_ids
                .insert(job_id, ExportRequestKind::WorkspaceImport);
        } else {
            self.data.export.workspace_import =
                ExportJobState::Failed(String::from("The persistence worker is not running."));
        }
    }

    pub(crate) fn on_export_done(
        &mut self,
        job_id: u64,
        result: Result<export::ExportSuccess, String>,
    ) {
        let Some(kind) = self.data.export_request_ids.remove(&job_id) else {
            return;
        };
        match kind {
            ExportRequestKind::Png => match result {
                Ok(success) => {
                    let message = format!(
                        "PNG {}x{} ({} bytes) saved to {}",
                        success.width,
                        success.height,
                        success.bytes,
                        success.path.display()
                    );
                    self.data.export.png = ExportJobState::Done(message.clone());
                    self.push_toast(StatusKind::Success, "PNG exported", message, None);
                }
                Err(error) => {
                    self.data.export.png = ExportJobState::Failed(error.clone());
                    self.push_error_toast("PNG export failed", error);
                }
            },
            ExportRequestKind::Csv => match result {
                Ok(success) => {
                    let message = format!(
                        "CSV ({} bytes) saved to {}",
                        success.bytes,
                        success.path.display()
                    );
                    self.data.export.csv = ExportJobState::Done(message.clone());
                    self.push_toast(StatusKind::Success, "CSV exported", message, None);
                }
                Err(error) => {
                    self.data.export.csv = ExportJobState::Failed(error.clone());
                    self.push_error_toast("CSV export failed", error);
                }
            },
            ExportRequestKind::WorkspaceExport => {
                // Exports report through the persistence worker.
            }
            ExportRequestKind::WorkspaceImport => {}
        }
    }

    pub(crate) fn on_workspace_exported(
        &mut self,
        request_id: u64,
        path: PathBuf,
        result: Result<u64, String>,
    ) {
        if self.data.export_request_ids.remove(&request_id)
            != Some(ExportRequestKind::WorkspaceExport)
        {
            return;
        }
        match result {
            Ok(bytes) => {
                let message = format!("Workspace exported ({} bytes) to {}", bytes, path.display());
                self.data.export.workspace_export = ExportJobState::Done(message.clone());
                self.push_toast(StatusKind::Success, "Workspace exported", message, None);
            }
            Err(error) => {
                self.data.export.workspace_export = ExportJobState::Failed(error.clone());
                self.push_error_toast("Workspace export failed", error);
            }
        }
    }

    pub(crate) fn on_workspace_imported(
        &mut self,
        request_id: u64,
        path: PathBuf,
        result: Result<WorkspaceDocument, String>,
    ) {
        if self.data.export_request_ids.remove(&request_id)
            != Some(ExportRequestKind::WorkspaceImport)
        {
            return;
        }
        match result {
            Ok(document) => {
                let summary = format!(
                    "{} studies, {} drawings, {} watchlists, {} layouts",
                    document.studies.len(),
                    document.drawings.len(),
                    document.watchlists.len(),
                    document.layouts.len()
                );
                self.data.export.workspace_import = ExportJobState::Done(format!(
                    "Parsed workspace ({summary}); confirm {} to apply.",
                    self.data.export.import_mode.label()
                ));
                self.data.export.pending_workspace = Some(PendingWorkspaceImport {
                    document,
                    path: path.display().to_string(),
                    mode: self.data.export.import_mode,
                });
                self.data.dialog = Some(Dialog::WorkspaceImportConfirm);
            }
            Err(error) => {
                self.data.export.workspace_import = ExportJobState::Failed(error.clone());
                self.push_error_toast("Workspace import failed", error);
            }
        }
    }

    pub(crate) fn confirm_workspace_import(&mut self) {
        let Some(pending) = self.data.export.pending_workspace.clone() else {
            self.close_dialog();
            return;
        };
        let current = self.build_document();
        let layout_id = self.data.layout_mode.layout_id().to_owned();
        let built = match pending.mode {
            WorkspaceImportMode::Replace => pending
                .document
                .validate()
                .map(|()| pending.document.clone())
                .map_err(|error| error.to_string()),
            WorkspaceImportMode::Merge => {
                import_into_document(&current, &pending.document, ImportMode::Merge)
                    .map_err(|error| error.to_string())
                    .and_then(|mut merged| {
                        // The app shows one active layout: rebind imported studies/drawings that
                        // referenced another layout or pane onto the active layout.
                        for study in &mut merged.studies {
                            if study.layout_id.as_deref() != Some(layout_id.as_str()) {
                                study.layout_id = Some(layout_id.clone());
                                if study
                                    .pane_id
                                    .as_deref()
                                    .and_then(drawings_ui::pane_index_from_id)
                                    .is_none()
                                {
                                    study.pane_id = Some(String::from("pane0"));
                                }
                            }
                        }
                        for drawing in &mut merged.drawings {
                            if drawing.layout_id.as_deref() != Some(layout_id.as_str()) {
                                drawing.layout_id = Some(layout_id.clone());
                                if drawing
                                    .pane_id
                                    .as_deref()
                                    .and_then(drawings_ui::pane_index_from_id)
                                    .is_none()
                                {
                                    drawing.pane_id = Some(String::from("pane0"));
                                }
                            }
                        }
                        merged.layouts = current.layouts.clone();
                        merged.active_layout = current.active_layout.clone();
                        merged
                            .validate()
                            .map(|()| merged)
                            .map_err(|error| error.to_string())
                    })
            }
        };
        match built {
            Ok(document) => self.apply_imported_workspace(document, pending.mode),
            Err(message) => {
                self.data.export.workspace_import = ExportJobState::Failed(message.clone());
                self.data.export.pending_workspace = None;
                if self.data.dialog == Some(Dialog::WorkspaceImportConfirm) {
                    self.data.dialog = None;
                }
                self.push_error_toast("Workspace import failed", message);
            }
        }
    }

    fn apply_imported_workspace(&mut self, document: WorkspaceDocument, mode: WorkspaceImportMode) {
        // A workspace import replaces every pane's source; end replay cleanly first so the
        // replayed pane's live view is restored before the imported document is applied.
        let _ = self.end_replay_for_reset("Workspace import");
        let mut warnings: Vec<String> = Vec::new();
        hydrate_document(&mut self.data, &document, &mut warnings);
        self.data.base_document = document;
        // An imported workspace (Replace or Merge) starts a fresh undo history: Ctrl+Z must
        // never restore pre-import panes/drawings/studies or drop imported content.
        self.data.history.clear();
        self.data.selected_drawings.clear();
        self.data.drawing_clipboard.clear();
        self.data.study_editor = None;
        self.drawing_drag = None;
        self.interaction_pane = None;
        if !warnings.is_empty() {
            let summary = format!(
                "Skipped {} invalid saved record(s); open Details.",
                warnings.len()
            );
            self.data.load_warnings = warnings.clone();
            self.data.recovery_notice = Some(RecoveryNotice {
                summary,
                details: warnings.clone(),
                warnings,
            });
        }
        self.data.dialog = None;
        self.data.export.pending_workspace = None;
        if self.data.panes[self.data.active_index()]
            .config
            .dataset
            .is_some()
        {
            self.data.feed_state = FeedState::Offline;
        } else {
            self.data.feed_state = FeedState::Live;
        }
        self.sync_visible_loads();
        self.request_quotes();
        self.data.persist_notify_save = true;
        self.enqueue_persist(true);
        let label = match mode {
            WorkspaceImportMode::Replace => "replace",
            WorkspaceImportMode::Merge => "merge",
        };
        let message = format!(
            "Workspace imported ({label}): {} studies, {} drawings.",
            self.data
                .panes
                .iter()
                .map(|pane| pane.studies.len())
                .sum::<usize>(),
            self.data
                .panes
                .iter()
                .map(|pane| pane.chart.drawings.len())
                .sum::<usize>()
        );
        self.data.export.workspace_import = ExportJobState::Done(message.clone());
        self.push_toast(StatusKind::Success, "Workspace imported", message, None);
    }
}
