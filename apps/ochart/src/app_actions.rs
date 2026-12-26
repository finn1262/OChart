//! Command execution, UI action handling and feature operations (studies, drawings, exports,
//! imports, workspace transfer) for [`App`].

use std::path::PathBuf;
use std::sync::Arc;

use ochart_alerts::{AlertDirection, AlertMode, AlertRule, AlertSeriesKey, MissedPolicy};
use ochart_core::Timeframe;
use ochart_data::{ColumnMap, ImportOptions};
use ochart_engine::DrawingTool;
use ochart_sdk::InputValue;
use ochart_storage::{ImportMode, WorkspaceDocument, import_into_document};
use ochart_ui::{StatusKind, UiAction};

use super::*;
use crate::alerts_ui::AlertEditorState;
use crate::commands::*;
use crate::drawings_ui;
use crate::export::{self, ExportJobState, ExportRequest, WorkspaceImportMode};
use crate::ids;
use crate::state::{
    COLUMN_MAP_FIELDS, DuplicatePolicyChoice, ExportRequestKind, ImportPreviewState, SaveFileKind,
    TimestampUnitChoice,
};
use crate::studies;

impl App {
    pub(crate) fn execute_command(&mut self, command: &str, now_ms: i64) -> bool {
        // Built-in study add commands: "studies.add.<key>".
        if let Some(key) = command.strip_prefix("studies.add.") {
            if BUILTIN_STUDIES
                .iter()
                .any(|(candidate, _, _)| *candidate == key)
            {
                self.add_study_to_active(key);
            }
            return true;
        }
        // Drawing tool commands: "tool.<storage id>".
        if let Some(tool_id) = command.strip_prefix("tool.") {
            let tool = drawings_ui::tool_from_storage_id(tool_id).unwrap_or(DrawingTool::Select);
            self.set_active_drawing_tool(tool);
            return true;
        }
        match command {
            CMD_PALETTE => self.ui.open_command_palette(),
            CMD_IMPORT => self.open_dialog(Dialog::Import),
            CMD_SETTINGS => self.open_dialog(Dialog::Settings),
            CMD_ABOUT => self.open_dialog(Dialog::About),
            CMD_ALERTS => self.open_alerts_tab(crate::alerts_ui::TAB_RULES),
            CMD_NOTIFICATIONS => self.open_notifications_center(),
            CMD_ALERT_NEW => self.open_alert_editor(None),
            CMD_REPLAY => self.open_replay_start(),
            CMD_REPLAY_EXIT => {
                self.exit_replay();
            }
            CMD_REPLAY_TOGGLE => self.replay_toggle(),
            CMD_REPLAY_STEP => {
                self.replay_step_forward();
            }
            CMD_SAVE_SNAPSHOT => {
                if let Err(error) = self.save_snapshot() {
                    self.push_error_toast("Save failed", error);
                }
            }
            CMD_UNDO => {
                self.undo();
            }
            CMD_REDO => {
                self.redo();
            }
            CMD_TOGGLE_THEME => {
                let next = match self.data.settings.theme {
                    AppThemeKind::Dark => AppThemeKind::Light,
                    AppThemeKind::Light | AppThemeKind::HighContrast => AppThemeKind::Dark,
                };
                self.set_theme(next);
            }
            CMD_THEME_DARK => self.set_theme(AppThemeKind::Dark),
            CMD_THEME_LIGHT => self.set_theme(AppThemeKind::Light),
            CMD_THEME_HIGH_CONTRAST => self.set_theme(AppThemeKind::HighContrast),
            CMD_LAYOUT_SINGLE => self.set_layout_mode_impl(LayoutMode::Single),
            CMD_LAYOUT_VERTICAL => self.set_layout_mode_impl(LayoutMode::TwoVertical),
            CMD_LAYOUT_HORIZONTAL => self.set_layout_mode_impl(LayoutMode::TwoHorizontal),
            CMD_LAYOUT_GRID => self.set_layout_mode_impl(LayoutMode::FourGrid),
            CMD_TOGGLE_WATCHLIST => {
                self.data.show_watchlist = !self.data.show_watchlist;
                self.mark_dirty();
            }
            CMD_ZOOM_IN => {
                self.data.active_pane_mut().chart.zoom_in();
            }
            CMD_ZOOM_OUT => {
                self.data.active_pane_mut().chart.zoom_out();
            }
            CMD_RESET_VIEW => {
                let dpi = self.viewport_dpi();
                let chart = &mut self.data.active_pane_mut().chart;
                chart.reset_view();
                for pane in &mut chart.panes {
                    let mut scale =
                        TimeScale::with_bar_width(DEFAULT_BAR_WIDTH_DIP * dpi.clamp(0.5, 4.0));
                    scale.right_offset = 5.0;
                    pane.time_scale = scale;
                }
                chart.refresh_scales();
            }
            CMD_STUDIES_PANEL => self.open_dialog(Dialog::Studies),
            CMD_DIAGNOSTICS => self.open_dialog(Dialog::Diagnostics),
            CMD_EXPORT => self.open_dialog(Dialog::Export),
            CMD_STUDY_TOGGLE_SWARM => {
                let next = !self.data.settings.study_swarm_enabled;
                self.set_study_swarm_enabled(next);
                self.push_toast(
                    StatusKind::Info,
                    "Compute swarm",
                    if next {
                        "Studies now run through the compute swarm on the study worker."
                    } else {
                        "Studies now run through the incremental runtime on the study worker."
                    },
                    None,
                );
            }
            CMD_SWARM_COMPARE => self.run_swarm_compare(),
            CMD_EXPORT_PNG => self.start_png_export(),
            CMD_EXPORT_CSV => self.start_csv_export(),
            CMD_EXPORT_WORKSPACE => self.start_workspace_export(),
            CMD_IMPORT_OPEN => self.open_last_import_dataset(),
            CMD_DRAW_COPY => self.copy_selected_drawings(),
            CMD_DRAW_CUT => self.cut_selected_drawings(),
            CMD_DRAW_PASTE => self.paste_drawings_clipboard(),
            CMD_DRAW_DUPLICATE => self.duplicate_selected_drawings(),
            CMD_DRAW_DELETE => self.delete_selected_drawings(),
            CMD_DRAW_EDIT_TEXT => self.open_drawing_text_editor(),
            CMD_DRAW_LOCK => self.toggle_lock_selected_drawings(),
            CMD_DRAW_UNLOCK_ALL => self.unlock_all_drawings(),
            CMD_DRAW_HIDE => self.hide_selected_drawings(),
            CMD_DRAW_SHOW_ALL => self.show_all_drawings(),
            CMD_DRAW_FRONT => self.reorder_selected_drawings(true),
            CMD_DRAW_BACK => self.reorder_selected_drawings(false),
            CMD_DRAW_RAISE => self.step_selected_drawings(true),
            CMD_DRAW_LOWER => self.step_selected_drawings(false),
            CMD_TOOL_SELECT => self.set_active_drawing_tool(DrawingTool::Select),
            _ => return false,
        }
        let _ = now_ms;
        true
    }

    // ----- UI actions ----------------------------------------------------------------------

    pub(crate) fn handle_actions(&mut self, actions: &[UiAction], now_ms: i64) {
        for action in actions {
            match action {
                UiAction::Clicked(widget) => self.handle_click(*widget, now_ms),
                UiAction::Toggled { id: widget, value } => {
                    self.handle_toggle(*widget, *value);
                }
                UiAction::TextChanged { id: widget, text } => {
                    self.handle_text_changed(*widget, text);
                }
                UiAction::TextCancelled { id: widget, text } => {
                    self.handle_text_changed(*widget, text);
                }
                UiAction::TextSubmitted { id: widget, text } => {
                    self.handle_text_submitted(*widget, text, now_ms);
                }
                UiAction::DropdownSelected { id: widget, index } => {
                    self.handle_dropdown(*widget, *index, now_ms);
                }
                UiAction::NumericChanged { id: widget, value } => {
                    self.handle_numeric(*widget, *value);
                }
                UiAction::ListSelected { id: widget, index }
                | UiAction::ListItemActivated { id: widget, index }
                    if *widget == ids::wl_list() =>
                {
                    self.select_watchlist_index(*index, now_ms);
                }
                UiAction::Command(command) => {
                    self.execute_command(command, now_ms);
                }
                UiAction::ModalClosed(modal) => {
                    if self.data.dialog.map(Dialog::modal_id) == Some(*modal) {
                        self.close_dialog();
                    }
                }
                UiAction::ToastDismissed(toast_id) => {
                    self.data.toasts.retain(|toast| toast.id != *toast_id);
                }
                UiAction::ToastAction { toast, action } => {
                    self.handle_toast_action(*toast, *action, now_ms);
                }
                UiAction::TabSelected { id, index } if *id == ids::alerts_tabs() => {
                    self.set_alert_tab(*index);
                }
                _ => {}
            }
        }
        self.data.pending_jobs = self.feed.pending_jobs();
    }

    fn handle_toast_action(&mut self, toast: Id, action: Id, _now_ms: i64) {
        if action == ids::toast_action_undo() {
            self.undo();
            self.data.toasts.retain(|item| item.id != toast);
        } else if action == ids::toast_dismiss(toast) {
            self.data.toasts.retain(|item| item.id != toast);
        } else if action == ids::toast_action_notifications() {
            self.data.toasts.retain(|item| item.id != toast);
            self.open_notifications_center();
        }
    }

    fn handle_click(&mut self, widget: Id, now_ms: i64) {
        if widget == ids::top_palette() {
            self.ui.open_command_palette();
        } else if widget == ids::top_settings() {
            self.open_dialog(Dialog::Settings);
        } else if widget == ids::top_alerts() {
            self.open_alerts_tab(crate::alerts_ui::TAB_RULES);
        } else if widget == ids::top_notifications() {
            self.open_notifications_center();
        } else if widget == ids::top_replay() {
            self.open_replay_start();
        } else if widget == ids::replay_start_begin() {
            self.start_replay_from_dialog();
        } else if widget == ids::replay_start_cancel() {
            self.close_dialog();
        } else if widget == ids::replay_play_pause() {
            self.replay_toggle();
        } else if widget == ids::replay_step() {
            self.replay_step_forward();
        } else if widget == ids::replay_step_back() {
            self.replay_step_back();
        } else if widget == ids::replay_jump_go() {
            self.do_replay_jump();
        } else if widget == ids::replay_exit() {
            self.exit_replay();
        } else if widget == ids::alerts_new() {
            self.open_alert_editor(None);
        } else if widget == ids::alerts_history() {
            self.set_alert_tab(crate::alerts_ui::TAB_HISTORY);
        } else if widget == ids::alerts_notifications() {
            self.open_notifications_center();
        } else if widget == ids::alert_editor_save() {
            self.save_alert_editor();
        } else if widget == ids::alert_editor_cancel() {
            self.close_alert_editor();
        } else if widget == ids::alert_editor_delete() {
            self.delete_editing_alert();
        } else if widget == ids::alert_history_clear() {
            self.alerts.engine.clear_log();
            self.mark_dirty();
        } else if widget == ids::notifications_read_all() {
            self.mark_notifications_read();
        } else if widget == ids::notifications_clear() {
            self.data.notifications.clear();
        } else if widget == ids::top_studies() {
            self.open_dialog(Dialog::Studies);
        } else if widget == ids::top_export() {
            self.open_dialog(Dialog::Export);
        } else if widget == ids::layout_single() {
            self.set_layout_mode_impl(LayoutMode::Single);
        } else if widget == ids::layout_vertical() {
            self.set_layout_mode_impl(LayoutMode::TwoVertical);
        } else if widget == ids::layout_horizontal() {
            self.set_layout_mode_impl(LayoutMode::TwoHorizontal);
        } else if widget == ids::layout_grid() {
            self.set_layout_mode_impl(LayoutMode::FourGrid);
        } else if widget == ids::wl_add() {
            let candidates = self.data.add_candidates();
            if let Some(symbol) = candidates
                .get(
                    self.data
                        .wl_candidate
                        .min(candidates.len().saturating_sub(1)),
                )
                .copied()
            {
                self.add_watchlist_symbol(symbol);
            }
        } else if widget == ids::wl_remove() {
            if let Some(index) = self.data.active_watchlist_index()
                && let Some(symbol) = self.data.watchlist.get(index).cloned()
            {
                self.remove_watchlist_symbol(&symbol);
            }
        } else if widget == ids::notice_details() || widget == ids::status_recovered() {
            if self.data.recovery_notice.is_some() {
                self.open_dialog(Dialog::Recovery);
            }
        } else if widget == ids::notice_dismiss() {
            self.data.recovery_notice = None;
        } else if widget == ids::settings_done()
            || widget == ids::about_close()
            || widget == ids::alerts_close()
            || widget == ids::recovery_close()
            || widget == ids::studies_done()
            || widget == ids::diagnostics_close()
            || widget == ids::export_close()
        {
            self.close_dialog();
        } else if widget == ids::about_copy() {
            let text = self.diagnostics_text();
            self.clipboard.set_text(&text);
            self.push_toast(
                StatusKind::Success,
                "Diagnostics copied",
                "App version, theme, renderer and layout details copied to the clipboard.",
                None,
            );
        } else if widget == ids::import_browse() {
            self.browse_import_file();
        } else if widget == ids::import_run() {
            self.start_import(now_ms);
        } else if widget == ids::import_preview() {
            self.start_import_preview();
        } else if widget == ids::import_open() {
            self.open_last_import_dataset();
        } else if widget == ids::import_cancel() {
            match &self.data.import.phase {
                ImportPhase::Running { .. } => {
                    if let Some(token) = self.data.import_cancel.take() {
                        token.cancel();
                    }
                    self.data.import.phase = ImportPhase::Configure;
                }
                ImportPhase::Done(_) => {
                    self.data.import.phase = ImportPhase::Configure;
                    self.data.import.preview = ImportPreviewState::Idle;
                }
                ImportPhase::Configure => {}
            }
        } else if widget == ids::import_close() {
            self.close_dialog();
        } else if widget == ids::studies_add() {
            let index = self
                .data
                .studies_panel_add
                .min(BUILTIN_STUDIES.len().saturating_sub(1));
            if let Some((key, _, _)) = BUILTIN_STUDIES.get(index) {
                self.add_study_to_active(key);
            }
        } else if widget == ids::studies_diag() {
            self.open_dialog(Dialog::Diagnostics);
        } else if widget == ids::study_editor_apply() {
            self.apply_study_editor();
        } else if widget == ids::study_editor_reset() {
            self.reset_study_editor();
        } else if widget == ids::study_editor_cancel() {
            self.close_dialog();
        } else if widget == ids::diagnostics_compare() {
            self.run_swarm_compare();
        } else if widget == ids::export_png_browse() {
            if let Some(path) =
                self.browse_save_file(SaveFileKind::Png, "ochart-pane.png", &mut ExportTarget::Png)
            {
                self.data.export.png_path = path;
            }
        } else if widget == ids::export_csv_browse() {
            if let Some(path) =
                self.browse_save_file(SaveFileKind::Csv, "ochart-bars.csv", &mut ExportTarget::Csv)
            {
                self.data.export.csv_path = path;
            }
        } else if widget == ids::export_ws_browse() {
            if let Some(path) = self.browse_save_file(
                SaveFileKind::Workspace,
                "ochart-workspace.json",
                &mut ExportTarget::WorkspaceExport,
            ) {
                self.data.export.workspace_path = path;
            }
        } else if widget == ids::export_import_browse() {
            if let Some(path) = self.browse_workspace_file() {
                self.data.export.import_path = path;
            }
        } else if widget == ids::export_png_run() {
            self.start_png_export();
        } else if widget == ids::export_csv_run() {
            self.start_csv_export();
        } else if widget == ids::export_ws_run() {
            self.start_workspace_export();
        } else if widget == ids::export_import_run() {
            self.start_workspace_import();
        } else if widget == ids::ws_import_confirm() {
            self.confirm_workspace_import();
        } else if widget == ids::ws_import_cancel() {
            self.close_dialog();
        } else if widget == ids::drawing_text_apply() {
            self.apply_drawing_text();
        } else if widget == ids::drawing_text_cancel() {
            self.close_dialog();
        } else if widget == ids::rail_undo() {
            self.undo();
        } else if widget == ids::rail_redo() {
            self.redo();
        } else if widget == ids::rail_delete() {
            self.delete_selected_drawings();
        } else if !(self.try_alert_row_click(widget)
            || self.try_study_row_click(widget)
            || self.try_indicator_menu_click(widget)
            || self.try_tool_rail_click(widget))
        {
            for index in 0..self.data.visible_panes() {
                if widget == ids::pane_retry(index) {
                    self.request_pane_history(index);
                    return;
                }
                if widget == ids::pane_feed_retry(index) {
                    self.retry_pane_feed(index);
                    return;
                }
            }
        }
    }

    fn try_study_row_click(&mut self, widget: Id) -> bool {
        let pane = self.data.active_index();
        let count = self.data.panes[pane].studies.len();
        for index in 0..count {
            if widget == ids::studies_row_up(index) {
                self.move_study(pane, index, -1);
                return true;
            }
            if widget == ids::studies_row_down(index) {
                self.move_study(pane, index, 1);
                return true;
            }
            if widget == ids::studies_row_settings(index) {
                self.open_study_settings(pane, index);
                return true;
            }
            if widget == ids::studies_row_remove(index) {
                self.remove_study(pane, index);
                return true;
            }
        }
        false
    }

    fn try_indicator_menu_click(&mut self, widget: Id) -> bool {
        for (key, _, _) in BUILTIN_STUDIES {
            if widget == ids::indicator_item(key) {
                self.add_study_to_active(key);
                return true;
            }
        }
        false
    }

    fn try_tool_rail_click(&mut self, widget: Id) -> bool {
        for (index, tool) in DrawingTool::ALL.iter().enumerate() {
            if widget == ids::rail_tool(index) {
                self.set_active_drawing_tool(*tool);
                return true;
            }
        }
        false
    }

    fn try_alert_row_click(&mut self, widget: Id) -> bool {
        let rule_ids: Vec<String> = self
            .alerts
            .engine
            .rules()
            .iter()
            .map(|rule| rule.id.clone())
            .collect();
        for rule_id in rule_ids {
            if widget == ids::alert_enable(&rule_id) {
                return false;
            }
            if widget == ids::alert_edit(&rule_id) {
                self.open_alert_editor(Some(&rule_id));
                return true;
            }
            if widget == ids::alert_delete(&rule_id) {
                self.delete_alert_rule(&rule_id);
                return true;
            }
            if widget == ids::alert_rearm(&rule_id) {
                if self.alerts.engine.rearm_rule(&rule_id).is_ok() {
                    self.mark_dirty();
                    let _ = self.push_toast(
                        StatusKind::Success,
                        "Alert re-armed",
                        format!("{rule_id} will trigger again on its next crossing."),
                        None,
                    );
                }
                return true;
            }
        }
        false
    }

    fn handle_toggle(&mut self, widget: Id, value: bool) {
        let rule_ids: Vec<String> = self
            .alerts
            .engine
            .rules()
            .iter()
            .map(|rule| rule.id.clone())
            .collect();
        if let Some(rule_id) = rule_ids
            .into_iter()
            .find(|rule_id| widget == ids::alert_enable(rule_id))
        {
            if self.alerts.engine.set_enabled(&rule_id, value).is_ok() {
                self.mark_dirty();
            }
            return;
        }
        if widget == ids::alert_editor_sound() {
            if let Some(editor) = self.data.alert_ui.editor.as_mut() {
                editor.sound = value;
            }
            return;
        }
        if widget == ids::settings_magnet() || widget == ids::rail_magnet() {
            self.set_magnet(value);
        } else if widget == ids::settings_reduced_motion() {
            self.set_reduced_motion(value);
        } else if widget == ids::settings_sound() {
            self.set_sound(value);
        } else if widget == ids::settings_webhook() {
            self.set_local_webhook_opt_in(value);
        } else if widget == ids::settings_study_swarm() || widget == ids::diagnostics_swarm_toggle()
        {
            self.set_study_swarm_enabled(value);
        } else if widget == ids::settings_export_scale() || widget == ids::export_png_scale2x() {
            self.set_export_scale_2x(value);
        } else if widget == ids::settings_export_drawings() || widget == ids::export_png_drawings()
        {
            self.set_export_include_drawings(value);
        } else if widget == ids::rail_hide() {
            self.data.hide_drawings = value;
            self.apply_drawing_flags();
        } else if widget == ids::rail_lock() {
            self.data.lock_drawings = value;
            self.apply_drawing_flags();
        } else if let Some((input_id, is_bool)) = self.editor_input_kind(widget)
            && is_bool
        {
            self.study_editor_set_value(&input_id, InputValue::Bool(value));
        }
    }

    fn editor_input_kind(&self, widget: Id) -> Option<(String, bool)> {
        let editor = self.data.study_editor.as_ref()?;
        let definition = self.data.catalog.get(&editor.indicator_id)?;
        for spec in definition.descriptor().inputs() {
            if widget == ids::study_editor_input(spec.id()) {
                let is_bool = matches!(spec.default_value(), InputValue::Bool(_));
                return Some((spec.id().to_owned(), is_bool));
            }
        }
        None
    }

    fn handle_text_changed(&mut self, widget: Id, text: &str) {
        if widget == ids::top_search() {
            self.data.search_text = text.to_owned();
        } else if widget == ids::import_path() {
            self.data.import.path = text.to_owned();
            self.reset_import_preview();
        } else if widget == ids::import_dataset() {
            self.data.import.dataset_name = text.to_owned();
        } else if let Some(index) =
            (0..COLUMN_MAP_FIELDS.len()).find(|index| widget == ids::import_map_field(*index))
        {
            self.data.import.column_map[index] = text.to_owned();
            self.reset_import_preview();
        } else if widget == ids::export_png_path() {
            self.data.export.png_path = text.to_owned();
        } else if widget == ids::export_csv_path() {
            self.data.export.csv_path = text.to_owned();
        } else if widget == ids::export_ws_path() {
            self.data.export.workspace_path = text.to_owned();
        } else if widget == ids::export_import_path() {
            self.data.export.import_path = text.to_owned();
        } else if widget == ids::drawing_text_input() {
            self.data.drawing_text_draft = text.to_owned();
        } else if widget == ids::alert_editor_level() {
            if let Some(editor) = self.data.alert_ui.editor.as_mut() {
                editor.level_text = text.to_owned();
                editor.error = None;
            }
        } else if widget == ids::alert_editor_webhook_url() {
            if let Some(editor) = self.data.alert_ui.editor.as_mut() {
                editor.webhook_url = text.to_owned();
                editor.error = None;
            }
        } else if widget == ids::alert_editor_webhook_secret() {
            if let Some(editor) = self.data.alert_ui.editor.as_mut() {
                // The visible text field only ever contains mask characters; the real secret
                // draft is updated from the edit and never exposed in the buffer/semantics.
                let old_masked = crate::alerts_ui::masked_secret(&editor.webhook_secret);
                crate::alerts_ui::apply_masked_secret_edit(
                    &mut editor.webhook_secret,
                    &old_masked,
                    text,
                );
                editor.error = None;
            }
            let masked = self
                .data
                .alert_ui
                .editor
                .as_ref()
                .map(|editor| crate::alerts_ui::masked_secret(&editor.webhook_secret))
                .unwrap_or_default();
            self.ui
                .set_text(ids::alert_editor_webhook_secret(), &masked);
        } else if widget == ids::replay_start_input() {
            self.data.replay_ui.start_input = text.to_owned();
            self.data.replay_ui.start_error = None;
        } else if widget == ids::replay_jump_input() {
            self.data.replay_ui.jump_input = text.to_owned();
        }
    }

    fn reset_import_preview(&mut self) {
        if !matches!(self.data.import.preview, ImportPreviewState::Idle) {
            self.data.import.preview = ImportPreviewState::Idle;
        }
    }

    pub(crate) fn clear_search(&mut self) {
        self.data.search_text.clear();
        self.ui.set_text(ids::top_search(), "");
    }

    fn handle_text_submitted(&mut self, widget: Id, _text: &str, now_ms: i64) {
        if widget == ids::top_search() {
            if let Some(symbol) = ui_shell::filtered_symbols_for(&self.data, &self.data.search_text)
                .first()
                .cloned()
            {
                let index = self.data.active_index();
                self.set_pane_symbol_impl(index, &symbol, "Change symbol");
                self.clear_search();
            }
        } else if widget == ids::drawing_text_input() {
            self.apply_drawing_text();
        } else if widget == ids::import_path() || widget == ids::import_dataset() {
            self.start_import(now_ms);
        } else if widget == ids::replay_start_input() {
            self.start_replay_from_dialog();
        } else if widget == ids::replay_jump_input() {
            self.do_replay_jump();
        }
    }

    fn handle_dropdown(&mut self, widget: Id, index: usize, _now_ms: i64) {
        if widget == ids::top_venue() {
            let codes = crate::live_feed::venue_codes(&self.data.venue_catalog);
            if let Some(code) = codes.get(index).cloned() {
                let pane_index = self.data.active_index();
                self.set_pane_venue_impl(pane_index, &code, "Change venue");
            }
        } else if widget == ids::top_symbol() {
            let pane_index = self.data.active_index();
            let matches = ui_shell::filtered_symbols_for(&self.data, &self.data.search_text);
            if let Some(symbol) = matches.get(index).cloned() {
                self.set_pane_symbol_impl(pane_index, &symbol, "Change symbol");
                self.clear_search();
            }
        } else if widget == ids::alert_editor_series() {
            if let Some(editor) = self.data.alert_ui.editor.as_mut()
                && index < editor.series_choices.len()
            {
                editor.series_index = index;
                editor.error = None;
            }
        } else if widget == ids::alert_editor_direction() {
            if let Some(editor) = self.data.alert_ui.editor.as_mut()
                && let Some(direction) = crate::alerts_ui::direction_options().get(index).copied()
            {
                editor.direction = direction;
            }
        } else if widget == ids::alert_editor_mode() {
            if let Some(editor) = self.data.alert_ui.editor.as_mut()
                && let Some(mode) = crate::alerts_ui::mode_options().get(index).copied()
            {
                editor.mode = mode;
            }
        } else if widget == ids::alert_editor_missed() {
            if let Some(editor) = self.data.alert_ui.editor.as_mut()
                && let Some(policy) = crate::alerts_ui::missed_options().get(index).copied()
            {
                editor.missed = policy;
            }
        } else if widget == ids::replay_speed() {
            if let Some(speed) = ochart_replay::Speed::ALL.get(index).copied() {
                self.replay_set_speed(speed);
            }
        } else if widget == ids::replay_start_mode() {
            if let Some(mode) = crate::replay_ui::ReplayStartMode::ALL.get(index).copied() {
                self.data.replay_ui.start_mode = mode;
                self.data.replay_ui.start_error = None;
            }
        } else if widget == ids::top_timeframe() {
            if let Some(timeframe) = Timeframe::ALL.get(index).copied() {
                let pane_index = self.data.active_index();
                self.set_pane_timeframe_impl(pane_index, timeframe, "Change timeframe");
            }
        } else if widget == ids::status_timezone() || widget == ids::settings_timezone() {
            if let Some(zone) = TimeZone::available().get(index).copied() {
                self.set_timezone(zone);
            }
        } else if widget == ids::settings_theme() {
            if let Some(kind) = AppThemeKind::ALL.get(index).copied() {
                self.set_theme(kind);
            }
        } else if widget == ids::import_format() {
            if let Some(choice) = ImportFormatChoice::ALL.get(index).copied() {
                self.data.import.format = choice;
                self.reset_import_preview();
            }
        } else if widget == ids::import_unit() {
            if let Some(choice) = TimestampUnitChoice::ALL.get(index).copied() {
                self.data.import.timestamp_unit = choice;
                self.reset_import_preview();
            }
        } else if widget == ids::import_dup_policy() {
            if let Some(choice) = DuplicatePolicyChoice::ALL.get(index).copied() {
                self.data.import.duplicate_policy = choice;
                self.reset_import_preview();
            }
        } else if widget == ids::export_import_mode() {
            if let Some(mode) = WorkspaceImportMode::ALL.get(index).copied() {
                self.data.export.import_mode = mode;
            }
        } else if widget == ids::studies_add_dropdown() {
            self.data.studies_panel_add = index.min(BUILTIN_STUDIES.len().saturating_sub(1));
        } else if widget == ids::wl_candidate() {
            let candidates = self.data.add_candidates();
            self.data.wl_candidate = index.min(candidates.len().saturating_sub(1));
        } else if let Some((input_id, choices)) = self.editor_choice_input(widget)
            && let Some(choice) = choices.get(index).cloned()
        {
            self.study_editor_set_value(&input_id, InputValue::Choice(choice));
        }
    }

    fn editor_choice_input(&self, widget: Id) -> Option<(String, Vec<String>)> {
        let editor = self.data.study_editor.as_ref()?;
        let definition = self.data.catalog.get(&editor.indicator_id)?;
        for spec in definition.descriptor().inputs() {
            if widget == ids::study_editor_input(spec.id())
                && matches!(spec.default_value(), InputValue::Choice(_))
            {
                return Some((spec.id().to_owned(), spec.choices().to_vec()));
            }
        }
        None
    }

    fn handle_numeric(&mut self, widget: Id, value: f64) {
        if !value.is_finite() {
            return;
        }
        if widget == ids::settings_swarm_workers() {
            let workers = value.round().clamp(1.0, 16.0) as u32;
            if self.data.settings.swarm_workers != workers {
                self.data.settings.swarm_workers = workers;
                self.mark_dirty();
            }
        } else if widget == ids::settings_swarm_budget() {
            let budget = ((value / 100.0).round() * 100.0).clamp(100.0, 1_000_000.0) as u64;
            if self.data.settings.swarm_budget_units != budget {
                self.data.settings.swarm_budget_units = budget;
                self.mark_dirty();
            }
        } else if let Some((input_id, is_int)) = self.editor_numeric_input(widget) {
            let value = if is_int {
                InputValue::Int(value.round() as i64)
            } else {
                InputValue::Float(value)
            };
            self.study_editor_set_value(&input_id, value);
        }
    }

    fn editor_numeric_input(&self, widget: Id) -> Option<(String, bool)> {
        let editor = self.data.study_editor.as_ref()?;
        let definition = self.data.catalog.get(&editor.indicator_id)?;
        for spec in definition.descriptor().inputs() {
            if widget == ids::study_editor_input(spec.id()) {
                return match spec.default_value() {
                    InputValue::Int(_) => Some((spec.id().to_owned(), true)),
                    InputValue::Float(_) => Some((spec.id().to_owned(), false)),
                    _ => None,
                };
            }
        }
        None
    }

    fn select_watchlist_index(&mut self, index: usize, now_ms: i64) {
        let _ = now_ms;
        let Some(symbol) = self.data.watchlist.get(index).cloned() else {
            return;
        };
        let pane_index = self.data.active_index();
        self.set_pane_symbol_impl(pane_index, &symbol, "Change symbol");
    }

    fn diagnostics_text(&self) -> String {
        let active = &self.data.panes[self.data.active_index()];
        format!(
            "{APP_NAME} {APP_VERSION}\nBackend: {}\nTheme: {}\nTimezone: {}\nDPI scale: {:.2}\nViewport: {}x{}\nReduced motion: {}\nLayout: {}\nActive pane: {} {} {}\nStudies: {}\nCompute swarm: {}\nWorkspace schema: {}\n",
            self.data.backend_name,
            self.data.settings.theme.id(),
            self.data.settings.timezone,
            self.data.viewport.dpi_scale,
            self.data.viewport.width_px,
            self.data.viewport.height_px,
            self.data.settings.reduced_motion,
            self.data.layout_mode.label(),
            active.config.venue,
            active.config.symbol,
            active.config.timeframe.code(),
            studies::studies_summary(active),
            if self.data.settings.study_swarm_enabled {
                "on"
            } else {
                "off"
            },
            SCHEMA_VERSION,
        )
    }

    // ----- studies -------------------------------------------------------------------------

    pub(crate) fn add_study_to_active(&mut self, indicator_id: &str) {
        let pane_index = self.data.active_index();
        let before = self.capture_edit();
        let result = studies::add_study(
            &self.data.catalog,
            &mut self.data.panes[pane_index].studies,
            indicator_id,
        );
        match result {
            Ok(instance_id) => {
                self.rebuild_pane_study_plots(pane_index);
                self.record_edit("Add study", before);
                self.submit_studies(pane_index);
                let name = self.data.panes[pane_index]
                    .studies
                    .iter()
                    .find(|study| study.id == instance_id)
                    .map(|study| study.name.clone())
                    .unwrap_or_else(|| indicator_id.to_owned());
                self.push_toast(
                    StatusKind::Info,
                    "Study added",
                    format!("{name} added to the active pane."),
                    None,
                );
            }
            Err(error) => self.push_error_toast("Cannot add study", error),
        }
    }

    pub(crate) fn remove_study(&mut self, pane: usize, index: usize) {
        let Some(pane_runtime) = self.data.panes.get(pane) else {
            return;
        };
        if index >= pane_runtime.studies.len() {
            return;
        }
        let before = self.capture_edit();
        let removed = self.data.panes[pane].studies.remove(index);
        self.rebuild_pane_study_plots(pane);
        if self
            .data
            .study_editor
            .as_ref()
            .is_some_and(|editor| editor.pane == pane && editor.instance_id == removed.id)
        {
            self.data.study_editor = None;
        }
        self.record_edit("Remove study", before);
    }

    pub(crate) fn move_study(&mut self, pane: usize, index: usize, delta: i32) {
        let count = self.data.panes.get(pane).map_or(0, |p| p.studies.len());
        let Some(target) = index.checked_add_signed(delta as isize) else {
            return;
        };
        if index >= count || target >= count {
            return;
        }
        let before = self.capture_edit();
        self.data.panes[pane].studies.swap(index, target);
        self.rebuild_pane_study_plots(pane);
        self.record_edit("Reorder studies", before);
    }

    pub(crate) fn open_study_settings(&mut self, pane: usize, index: usize) {
        let Some(instance) = self
            .data
            .panes
            .get(pane)
            .and_then(|pane| pane.studies.get(index))
            .cloned()
        else {
            return;
        };
        self.data.study_editor = Some(StudyEditorState::new(pane, &instance));
        self.data.dialog = Some(Dialog::StudySettings);
    }

    pub(crate) fn reset_study_editor(&mut self) {
        let Some(editor) = self.data.study_editor.as_mut() else {
            return;
        };
        let Some(descriptor) = self
            .data
            .catalog
            .get(&editor.indicator_id)
            .map(|definition| definition.descriptor().clone())
        else {
            return;
        };
        editor.reset_to_defaults(&descriptor);
    }

    fn study_editor_set_value(&mut self, input_id: &str, value: InputValue) {
        let catalog = &self.data.catalog;
        let Some(editor) = self.data.study_editor.as_mut() else {
            return;
        };
        editor.set_value(input_id, value);
        let _ = editor.validate(catalog);
    }

    pub(crate) fn apply_study_editor(&mut self) {
        let Some(editor) = self.data.study_editor.clone() else {
            return;
        };
        let mut editor = editor;
        let settings = match editor.validate(&self.data.catalog) {
            Ok(settings) => settings,
            Err(_) => {
                self.data.study_editor = Some(editor);
                return;
            }
        };
        let pane = editor.pane;
        let Some(instance_index) = self.data.panes.get(pane).and_then(|pane_runtime| {
            pane_runtime
                .studies
                .iter()
                .position(|study| study.id == editor.instance_id)
        }) else {
            self.close_dialog();
            return;
        };
        let before = self.capture_edit();
        {
            let instance = &mut self.data.panes[pane].studies[instance_index];
            instance.settings = settings;
            instance.mark_calculating();
        }
        self.rebuild_pane_study_plots(pane);
        self.data.study_editor = None;
        self.data.dialog = None;
        self.submit_studies(pane);
        self.record_edit("Change study settings", before);
    }

    pub(crate) fn run_swarm_compare(&mut self) {
        if self.data.swarm_compare.is_some() {
            return;
        }
        let pane_index = self.data.active_index();
        let pane = &self.data.panes[pane_index];
        self.data.swarm_compare_error = None;
        if pane.studies.is_empty() {
            self.data.swarm_compare_error = Some(String::from(
                "Add a study to the active pane before comparing.",
            ));
            return;
        }
        let Some(series) = pane.config.series_key() else {
            self.data.swarm_compare_error = Some(String::from("Invalid pane series."));
            return;
        };
        if !pane.is_loaded() || pane.bars.is_empty() {
            self.data.swarm_compare_error = Some(String::from(
                "The active pane has no loaded bars to compute.",
            ));
            return;
        }
        let specs: Vec<studies::StudySpec> = pane
            .studies
            .iter()
            .map(|study| studies::StudySpec {
                instance_id: study.id.clone(),
                indicator_id: study.indicator_id.clone(),
                settings: study.settings.clone(),
            })
            .collect();
        let request_id = self.data.study_job_counter;
        self.data.study_job_counter = self.data.study_job_counter.wrapping_add(1).max(1);
        self.data.swarm_compare_result = None;
        let sent = self.study_mgr.request_compute(StudyRequestMsg::Compare {
            request_id,
            series,
            revision: pane.series_revision,
            bars: Arc::new(pane.bars.clone()),
            workers: self.data.settings.swarm_workers as usize,
            budget_units: self.data.settings.swarm_budget_units,
            specs,
        });
        if sent {
            self.data.swarm_compare = Some(SwarmCompareState::Running { request_id });
        } else {
            self.data.swarm_compare_error = Some(String::from("The study worker is not running."));
        }
    }

    // ----- drawings ------------------------------------------------------------------------

    pub(crate) fn set_active_drawing_tool(&mut self, tool: DrawingTool) {
        let pane = self.data.active_index();
        self.data.panes[pane].chart.set_drawing_tool(tool);
        self.drawing_drag = None;
        self.interaction_pane = None;
        self.data.drawing_text_target = None;
    }

    fn selected_ids(&self) -> Vec<ochart_engine::DrawingId> {
        let pane = self.data.active_index();
        let chart = &self.data.panes[pane].chart;
        let mut ids: Vec<ochart_engine::DrawingId> = self
            .data
            .selected_drawings
            .iter()
            .copied()
            .filter(|id| chart.drawing(*id).is_some())
            .collect();
        if let Some(primary) = chart.selection
            && chart.drawing(primary).is_some()
            && !ids.contains(&primary)
        {
            ids.push(primary);
        }
        ids
    }

    fn set_selected_ids(&mut self, ids: Vec<ochart_engine::DrawingId>) {
        let pane = self.data.active_index();
        let primary = ids.last().copied();
        self.data.selected_drawings = ids;
        let _ = self.data.panes[pane].chart.select_drawing(primary);
    }

    pub(crate) fn copy_selected_drawings(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        let copied = drawings_ui::copy_drawings(&self.data.panes[pane].chart, &ids);
        if copied.is_empty() {
            self.push_toast(
                StatusKind::Info,
                "Nothing to copy",
                "Select a drawing on the active pane first.",
                None,
            );
            return;
        }
        let count = copied.len();
        self.data.drawing_clipboard = copied;
        self.push_toast(
            StatusKind::Info,
            "Drawings copied",
            format!("{count} drawing(s) copied."),
            None,
        );
    }

    pub(crate) fn cut_selected_drawings(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        let copied = drawings_ui::copy_drawings(&self.data.panes[pane].chart, &ids);
        if copied.is_empty() {
            return;
        }
        self.data.drawing_clipboard = copied;
        let before = self.capture_edit();
        for id in &ids {
            self.data.panes[pane].chart.delete_drawing(*id);
        }
        self.data.selected_drawings.clear();
        self.record_edit("Cut drawings", before);
    }

    pub(crate) fn paste_drawings_clipboard(&mut self) {
        if self.data.drawing_clipboard.is_empty() {
            return;
        }
        let pane = self.data.active_index();
        let before = self.capture_edit();
        let step = drawings_ui::pane_bar_step_ms(&self.data.panes[pane]);
        let clipboard = self.data.drawing_clipboard.clone();
        let created =
            drawings_ui::paste_drawings(&mut self.data.panes[pane].chart, &clipboard, step);
        if created.is_empty() {
            return;
        }
        self.set_selected_ids(created);
        self.record_edit("Paste drawings", before);
    }

    pub(crate) fn duplicate_selected_drawings(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let created = drawings_ui::duplicate_drawings(&mut self.data.panes[pane].chart, &ids);
        if created.is_empty() {
            return;
        }
        self.set_selected_ids(created);
        self.record_edit("Duplicate drawings", before);
    }

    pub(crate) fn delete_selected_drawings(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let mut removed = 0usize;
        for id in &ids {
            if self.data.panes[pane].chart.delete_drawing(*id).is_some() {
                removed += 1;
            }
        }
        if removed == 0 {
            return;
        }
        self.data.selected_drawings.clear();
        self.record_edit("Delete drawings", before);
        self.push_toast(
            StatusKind::Info,
            "Drawing deleted",
            format!("{removed} drawing(s) removed from the active pane."),
            None,
        );
    }

    pub(crate) fn toggle_lock_selected_drawings(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let mut changed = false;
        for id in ids {
            if let Some(drawing) = chart.drawing(id) {
                let locked = drawing.locked;
                if chart.set_drawing_locked(id, !locked) {
                    changed = true;
                }
            }
        }
        if changed {
            self.record_edit("Lock/unlock drawings", before);
        }
    }

    pub(crate) fn unlock_all_drawings(&mut self) {
        let pane = self.data.active_index();
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let ids: Vec<_> = chart
            .drawings
            .iter()
            .filter(|drawing| drawing.locked)
            .map(|drawing| drawing.id)
            .collect();
        let mut changed = false;
        for id in ids {
            changed |= chart.set_drawing_locked(id, false);
        }
        if changed {
            self.record_edit("Unlock all drawings", before);
        }
    }

    pub(crate) fn hide_selected_drawings(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let mut changed = false;
        for id in &ids {
            if let Some(drawing) = chart.drawing(*id)
                && drawing.visible
                && chart.set_drawing_visible(*id, false)
            {
                changed = true;
            }
        }
        if changed {
            self.data.selected_drawings.clear();
            let _ = self.data.panes[pane].chart.select_drawing(None);
            self.record_edit("Hide drawings", before);
        }
    }

    pub(crate) fn show_all_drawings(&mut self) {
        let pane = self.data.active_index();
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let ids: Vec<_> = chart
            .drawings
            .iter()
            .filter(|drawing| !drawing.visible)
            .map(|drawing| drawing.id)
            .collect();
        let mut changed = false;
        for id in ids {
            changed |= chart.set_drawing_visible(id, true);
        }
        if changed {
            self.record_edit("Show drawings", before);
        }
    }

    pub(crate) fn reorder_selected_drawings(&mut self, front: bool) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let order_changed = chart.snapshot_drawings();
        if front {
            for id in &ids {
                chart.bring_to_front(*id);
            }
        } else {
            for id in ids.iter().rev() {
                chart.send_to_back(*id);
            }
        }
        let after = chart.snapshot_drawings();
        if after != order_changed {
            self.record_edit(
                if front {
                    "Bring drawings to front"
                } else {
                    "Send drawings to back"
                },
                before,
            );
        }
    }

    pub(crate) fn step_selected_drawings(&mut self, raise: bool) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let mut changed = false;
        if raise {
            for id in ids.iter().rev() {
                changed |= chart.raise_drawing(*id);
            }
        } else {
            for id in ids.iter() {
                changed |= chart.lower_drawing(*id);
            }
        }
        if changed {
            self.record_edit(
                if raise {
                    "Raise drawing"
                } else {
                    "Lower drawing"
                },
                before,
            );
        }
    }

    pub(crate) fn open_drawing_text_editor(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        let target = ids.iter().find_map(|id| {
            self.data.panes[pane]
                .chart
                .drawing(*id)
                .filter(|drawing| drawing.tool == DrawingTool::Text)
                .map(|drawing| (drawing.id, drawing.text.clone()))
        });
        match target {
            Some((id, text)) => {
                self.data.drawing_text_draft = text.unwrap_or_else(|| String::from("Text"));
                self.data.drawing_text_target = Some((pane, id));
                self.data.dialog = Some(Dialog::DrawingText);
            }
            None => {
                self.push_toast(
                    StatusKind::Info,
                    "Text drawing",
                    "Select a Text drawing on the active pane to edit its text.",
                    None,
                );
            }
        }
    }

    pub(crate) fn apply_drawing_text(&mut self) {
        let Some((pane, id)) = self.data.drawing_text_target.take() else {
            self.close_dialog();
            return;
        };
        let cleaned = drawings_ui::sanitize_drawing_text(&self.data.drawing_text_draft);
        let before = self.capture_edit();
        let changed = self
            .data
            .panes
            .get_mut(pane)
            .is_some_and(|pane| pane.chart.set_drawing_text(id, cleaned));
        if changed {
            self.record_edit("Edit drawing text", before);
        }
        self.data.drawing_text_draft.clear();
        if self.data.dialog == Some(Dialog::DrawingText) {
            self.data.dialog = None;
        }
    }

    pub(crate) fn apply_drawing_flags(&mut self) {
        let hide = self.data.hide_drawings;
        let lock = self.data.lock_drawings;
        for pane in &mut self.data.panes {
            let ids: Vec<_> = pane
                .chart
                .drawings
                .iter()
                .map(|drawing| drawing.id)
                .collect();
            for id in ids {
                pane.chart.set_drawing_visible(id, !hide);
                pane.chart.set_drawing_locked(id, lock);
            }
        }
        self.mark_dirty();
    }

    // ----- import --------------------------------------------------------------------------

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

    fn browse_save_file(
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

    fn browse_workspace_file(&mut self) -> Option<String> {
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

    // ----- exports and workspace transfer --------------------------------------------------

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

impl App {
    // ----- alerts dialog and rule editor ---------------------------------------------------

    /// Opens the Alerts dialog on the given tab (0 rules, 1 history, 2 notifications).
    pub(crate) fn open_alerts_tab(&mut self, tab: usize) {
        self.data.dialog = Some(Dialog::Alerts);
        self.set_alert_tab(tab);
    }

    /// Selects the Alerts dialog tab; opening the notifications tab marks entries read.
    pub(crate) fn set_alert_tab(&mut self, tab: usize) {
        let tab = tab.min(crate::alerts_ui::ALERT_TABS.len().saturating_sub(1));
        self.data.alert_ui.tab = tab;
        if tab == crate::alerts_ui::TAB_NOTIFICATIONS {
            self.mark_notifications_read();
        }
    }

    /// Marks every notification center entry as read.
    pub(crate) fn mark_notifications_read(&mut self) {
        for entry in &mut self.data.notifications {
            entry.read = true;
        }
    }

    /// Opens the Alerts dialog on the notification center tab.
    pub(crate) fn open_notifications_center(&mut self) {
        self.open_alerts_tab(crate::alerts_ui::TAB_NOTIFICATIONS);
    }

    /// Sets the global alert sound switch.
    pub fn set_sound(&mut self, on: bool) {
        if self.data.settings.sound != on {
            self.data.settings.sound = on;
            self.mark_dirty();
        }
    }

    /// Sets the explicit opt-in that allows loopback/private webhook endpoints.
    pub fn set_local_webhook_opt_in(&mut self, on: bool) {
        if self.data.settings.local_webhook_opt_in != on {
            self.data.settings.local_webhook_opt_in = on;
            self.mark_dirty();
        }
    }

    fn editor_error(&mut self, message: impl Into<String>) {
        if let Some(editor) = self.data.alert_ui.editor.as_mut() {
            editor.error = Some(message.into());
        }
    }

    /// Opens the alert rule editor for a new rule (`None`) or an existing rule id.
    pub(crate) fn open_alert_editor(&mut self, rule_id: Option<&str>) {
        let active = self.data.active_index();
        let existing = rule_id.and_then(|id| self.alerts.engine.rule(id).cloned());
        let active_key = self.data.panes[active]
            .config
            .series_key()
            .map(|key| AlertSeriesKey::from_series_key(&key));
        let Some(active_key) = active_key else {
            self.push_error_toast("Alert rule", "The active pane has no valid series.");
            return;
        };
        let pane_keys: Vec<AlertSeriesKey> = self
            .data
            .panes
            .iter()
            .filter_map(|pane| {
                pane.config
                    .series_key()
                    .map(|key| AlertSeriesKey::from_series_key(&key))
            })
            .collect();
        let pane_refs: Vec<&AlertSeriesKey> = pane_keys.iter().collect();
        let choices = crate::alerts_ui::series_choices(
            &active_key,
            &pane_refs,
            existing.as_ref().map(|rule| rule.series.clone()),
        );
        let editor = match &existing {
            Some(rule) => {
                let series_index = choices
                    .iter()
                    .position(|choice| choice == &rule.series)
                    .unwrap_or(0);
                AlertEditorState {
                    editing_id: Some(rule.id.clone()),
                    series_choices: choices,
                    series_index,
                    level_text: format!("{}", rule.level),
                    direction: rule.direction,
                    mode: rule.mode,
                    missed: rule.missed_policy,
                    sound: rule.sound,
                    webhook_url: rule.webhook_url.clone().unwrap_or_default(),
                    webhook_secret: String::new(),
                    error: None,
                }
            }
            None => {
                let default_level = self.data.panes[active]
                    .bars
                    .last()
                    .map(|bar| bar.close())
                    .filter(|close| close.is_finite())
                    .unwrap_or(0.0);
                AlertEditorState {
                    editing_id: None,
                    series_choices: choices,
                    series_index: 0,
                    level_text: format!("{default_level:.2}"),
                    direction: AlertDirection::Above,
                    mode: AlertMode::EveryCrossing,
                    missed: MissedPolicy::IgnoreMissed,
                    sound: true,
                    webhook_url: String::new(),
                    webhook_secret: String::new(),
                    error: None,
                }
            }
        };
        self.data.alert_ui.editor = Some(editor);
        self.data.dialog = Some(Dialog::AlertEditor);
    }

    /// Cancels the rule editor, wiping the secret draft and returning to the Alerts dialog.
    pub(crate) fn close_alert_editor(&mut self) {
        if let Some(editor) = self.data.alert_ui.editor.as_mut() {
            editor.webhook_secret.clear();
        }
        self.data.alert_ui.editor = None;
        if self.data.dialog == Some(Dialog::AlertEditor) {
            self.data.dialog = Some(Dialog::Alerts);
        }
    }

    /// Saves the alert editor draft into the engine (and DPAPI store for webhook secrets).
    pub(crate) fn save_alert_editor(&mut self) {
        let Some(draft) = self.data.alert_ui.editor.clone() else {
            return;
        };
        let Some(series) = draft.series_choices.get(draft.series_index).cloned() else {
            self.editor_error("Pick a series for the rule.");
            return;
        };
        let level = match crate::alerts_ui::parse_level(&draft.level_text) {
            Ok(level) => level,
            Err(error) => {
                self.editor_error(error);
                return;
            }
        };
        let existing = draft
            .editing_id
            .as_deref()
            .and_then(|id| self.alerts.engine.rule(id).cloned());
        let url = draft.webhook_url.trim().to_owned();
        let secret_draft = draft
            .webhook_secret
            .trim_end_matches(['\r', '\n'])
            .to_owned();
        let existing_secret_id = existing
            .as_ref()
            .and_then(|rule| rule.webhook_secret_id.clone());
        // Cheap UI-thread checks only (no DNS, no DPAPI, no file access): URL syntax, scheme,
        // userinfo, IP-literal SSRF policy, and whether the draft/rule carries a signing-secret
        // id. Whether that secret blob actually exists, the full resolve-then-check SSRF
        // validation, and every DPAPI/file secret operation run on `ochart-alert-save`.
        if !url.is_empty()
            && let Err(error) = crate::alerts_ui::validate_webhook_url_syntax(
                &url,
                self.data.settings.local_webhook_opt_in,
            )
        {
            self.editor_error(format!("Webhook URL rejected: {error}"));
            return;
        }
        if url.is_empty() && !secret_draft.trim().is_empty() {
            self.editor_error("Enter a webhook URL or clear the webhook secret.");
            return;
        }
        if !url.is_empty() && secret_draft.trim().is_empty() && existing_secret_id.is_none() {
            self.editor_error("Enter the webhook signing secret (stored encrypted with DPAPI).");
            return;
        }
        // Rule ids are only consumed once the cheap checks above pass (a rejected draft never
        // skips a sequence number).
        let id = match &draft.editing_id {
            Some(id) => id.clone(),
            None => loop {
                let seq = self.data.alert_ui.next_rule_seq.max(1);
                self.data.alert_ui.next_rule_seq = seq.wrapping_add(1).max(1);
                let candidate = format!("rule-{seq}");
                if self.alerts.engine.rule(&candidate).is_none() {
                    break candidate;
                }
            },
        };
        let webhook: Option<(String, String, Option<String>)> = if url.is_empty() {
            None
        } else if secret_draft.trim().is_empty() {
            existing_secret_id
                .clone()
                .map(|secret_id| (url.clone(), secret_id, None))
        } else {
            let secret_id = existing_secret_id
                .clone()
                .unwrap_or_else(|| format!("{id}-webhook"));
            Some((url.clone(), secret_id, Some(secret_draft)))
        };
        let created_ms = existing
            .as_ref()
            .map(|rule| rule.created_ms)
            .unwrap_or(self.data.now_ms);
        let enabled = existing.as_ref().map(|rule| rule.enabled).unwrap_or(true);
        let built = AlertRule::new(id.clone(), series, level, draft.direction).map(|rule| {
            rule.with_mode(draft.mode)
                .with_enabled(enabled)
                .with_sound(draft.sound)
                .with_missed_policy(draft.missed)
                .with_created_ms(created_ms)
        });
        let mut rule = match built {
            Ok(rule) => rule,
            Err(error) => {
                self.editor_error(format!("Invalid rule: {error}"));
                return;
            }
        };
        let mut pending_validation: Option<(String, String, Option<String>)> = None;
        rule = match webhook {
            Some((url, secret_id, new_secret)) => {
                pending_validation = Some((url.clone(), secret_id.clone(), new_secret));
                rule.with_webhook(url, secret_id)
            }
            None => rule.without_webhook(),
        };
        let outcome = match &draft.editing_id {
            Some(_editing) => self.alerts.engine.update_rule(rule),
            None => self.alerts.engine.add_rule(rule),
        };
        if let Err(error) = outcome {
            self.editor_error(format!("Could not save rule: {error}"));
            return;
        }
        // The rule is saved immediately. Full webhook validation (+ DPAPI secret write) is
        // queued on the `ochart-alert-save` worker; until it succeeds the rule's webhook shows
        // as validating and webhook deliveries are skipped (the alert itself stays active).
        let mut validation_note = None;
        match pending_validation {
            Some((url, secret_id, new_secret)) => {
                let generation = self.data.alert_ui.next_webhook_generation.max(1);
                self.data.alert_ui.next_webhook_generation = generation.wrapping_add(1).max(1);
                self.data
                    .alert_ui
                    .webhook_generations
                    .insert(id.clone(), generation);
                self.data.alert_ui.webhook_validation.insert(
                    id.clone(),
                    crate::alerts_ui::WebhookValidationState::Pending,
                );
                let allow_local = self.data.settings.local_webhook_opt_in;
                if self.alerts.queue_webhook_validation(
                    &id,
                    generation,
                    &url,
                    &secret_id,
                    new_secret,
                    allow_local,
                ) {
                    validation_note = Some(String::from(" Validating the webhook URL..."));
                } else {
                    self.data.alert_ui.webhook_validation.insert(
                        id.clone(),
                        crate::alerts_ui::WebhookValidationState::Invalid(String::from(
                            "validation worker is not running",
                        )),
                    );
                    validation_note = Some(String::from(
                        " Webhook validation worker is not running; webhook disabled.",
                    ));
                }
            }
            None => {
                self.data.alert_ui.webhook_validation.remove(&id);
                self.data.alert_ui.webhook_generations.remove(&id);
            }
        }
        // Old secrets are removed on the worker when no remaining rule references them.
        if let Some(old_secret) = existing
            .as_ref()
            .and_then(|rule| rule.webhook_secret_id.clone())
        {
            let still_used = self
                .alerts
                .engine
                .rule(&id)
                .and_then(|rule| rule.webhook_secret_id.as_deref())
                == Some(old_secret.as_str());
            if !still_used {
                self.alerts.prune_secret(&old_secret);
            }
        }
        if let Some(editor) = self.data.alert_ui.editor.as_mut() {
            editor.webhook_secret.clear();
        }
        self.data.alert_ui.editor = None;
        self.data.alert_ui.tab = crate::alerts_ui::TAB_RULES;
        self.data.dialog = Some(Dialog::Alerts);
        self.mark_dirty();
        let _ = self.push_toast(
            StatusKind::Success,
            "Alert rule saved",
            format!(
                "Rule {id} is evaluated on closed bars only.{}",
                validation_note.unwrap_or_default()
            ),
            None,
        );
    }

    /// Deletes a rule (and its DPAPI secret blob when no rule references it).
    pub(crate) fn delete_alert_rule(&mut self, rule_id: &str) {
        let secret_id = self
            .alerts
            .engine
            .rule(rule_id)
            .and_then(|rule| rule.webhook_secret_id.clone());
        if self.alerts.engine.remove_rule(rule_id) {
            // Forget the rule's webhook validation state/generation so an in-flight save result
            // for the deleted rule is ignored (no state entry, toast or notification).
            self.data.alert_ui.webhook_validation.remove(rule_id);
            self.data.alert_ui.webhook_generations.remove(rule_id);
            if let Some(secret_id) = secret_id {
                self.alerts.prune_secret(&secret_id);
            }
            self.mark_dirty();
            let _ = self.push_toast(
                StatusKind::Info,
                "Alert rule deleted",
                format!("Rule {rule_id} was removed."),
                None,
            );
        }
    }

    /// Deletes the rule open in the editor and returns to the Alerts dialog.
    pub(crate) fn delete_editing_alert(&mut self) {
        let Some(editing) = self
            .data
            .alert_ui
            .editor
            .as_ref()
            .and_then(|editor| editor.editing_id.clone())
        else {
            return;
        };
        self.delete_alert_rule(&editing);
        if let Some(editor) = self.data.alert_ui.editor.as_mut() {
            editor.webhook_secret.clear();
        }
        self.data.alert_ui.editor = None;
        self.data.alert_ui.tab = crate::alerts_ui::TAB_RULES;
        self.data.dialog = Some(Dialog::Alerts);
    }

    // ----- replay actions -------------------------------------------------------------------

    /// Starts replay from the start dialog's current draft, or shows the error in the dialog.
    pub(crate) fn start_replay_from_dialog(&mut self) {
        let mode = self.data.replay_ui.start_mode;
        let input = self.data.replay_ui.start_input.clone();
        match self.start_replay(mode, &input) {
            Ok(()) => {
                self.data.replay_ui.start_error = None;
                self.data.dialog = None;
            }
            Err(error) => {
                self.data.replay_ui.start_error = Some(error);
            }
        }
    }

    /// Applies the replay bar jump-to-date input.
    pub(crate) fn do_replay_jump(&mut self) {
        let input = self.data.replay_ui.jump_input.clone();
        match self.replay_jump(&input) {
            Ok(_) => {
                self.data.replay_ui.jump_input.clear();
            }
            Err(error) => {
                let _ = self.push_toast(StatusKind::Warning, "Replay jump", error, None);
            }
        }
    }

    // ----- live venue selection -------------------------------------------------------------

    /// Switches pane `index` to `venue` (`DEMO` or a wave-1 venue code), choosing a canonical
    /// default symbol when the current symbol is not valid on the new venue.
    pub(crate) fn set_pane_venue_impl(&mut self, index: usize, venue: &str, label: &str) {
        if self.block_replay_pane_reset(index, &format!("Changing the venue ({label})")) {
            return;
        }
        let requested = venue.trim();
        let target = if requested.eq_ignore_ascii_case(DEMO_VENUE) {
            String::from(DEMO_VENUE)
        } else {
            let Some(info) = crate::live_feed::venue_for(&self.data.venue_catalog, requested)
            else {
                return;
            };
            info.code.clone()
        };
        let Some(pane) = self.data.panes.get(index) else {
            return;
        };
        if pane.config.venue == target && pane.config.dataset.is_none() {
            if !target.eq_ignore_ascii_case(DEMO_VENUE) {
                // Re-selecting the same live venue on an offline/error pane retries the feed.
                let _ = self.retry_pane_feed(index);
            }
            return;
        }
        let before = self.capture_edit();
        let current_symbol = pane.config.symbol.clone();
        let symbol = if target == DEMO_VENUE {
            if DEMO_SYMBOLS.contains(&current_symbol.as_str()) {
                current_symbol
            } else {
                String::from(DEFAULT_WATCHLIST[0])
            }
        } else {
            // Keep the current symbol only when the destination venue lists it among its
            // canonical default symbols; otherwise pick that venue's default symbol.
            let listed_default = self
                .adapter_provider
                .adapter(&target)
                .is_some_and(|adapter| {
                    adapter
                        .default_symbols()
                        .iter()
                        .any(|symbol| symbol.symbol() == current_symbol)
                })
                || self
                    .data
                    .venue_catalog
                    .iter()
                    .find(|info| info.code == target)
                    .is_some_and(|info| {
                        info.symbols.iter().any(|symbol| symbol == &current_symbol)
                    });
            if listed_default {
                current_symbol
            } else {
                let from_adapter = self
                    .adapter_provider
                    .adapter(&target)
                    .and_then(|adapter| adapter.default_symbols().into_iter().next())
                    .map(|symbol| symbol.symbol().to_owned());
                let from_catalog = self
                    .data
                    .venue_catalog
                    .iter()
                    .find(|info| info.code == target)
                    .and_then(|info| info.symbols.first().cloned());
                match from_adapter.or(from_catalog) {
                    Some(symbol) => symbol,
                    None => return,
                }
            }
        };
        self.live_feed.cancel_pane(index);
        if let Some(pane) = self.data.panes.get_mut(index) {
            pane.config.venue = target;
            pane.config.symbol = symbol;
            pane.config.dataset = None;
        }
        self.reset_pane_runtime(index);
        if index < self.data.visible_panes() {
            self.request_pane_history(index);
        }
        self.refresh_status_if_pane(index);
        self.record_edit(label, before);
    }
}

/// Target hint used by browse clicks (kept simple; fields are updated by the caller).
pub(crate) enum ExportTarget {
    Png,
    Csv,
    WorkspaceExport,
}
