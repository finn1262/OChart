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
use crate::chart_settings::{BackgroundMode, ChartColorField, PRESET_COLORS};
use crate::commands::*;
use crate::drawings_ui;
use crate::export::{self, ExportJobState, ExportRequest, WorkspaceImportMode};
use crate::ids;
use crate::state::{
    COLUMN_MAP_FIELDS, DuplicatePolicyChoice, ExportRequestKind, ImportPreviewState, SaveFileKind,
    TimestampUnitChoice,
};
use crate::studies;

mod alerts_replay;
mod drawings;
mod live_venue;
mod studies_ops;
mod symbol_search;
mod workspace;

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
            CMD_SEARCH_SYMBOL => self.open_symbol_search(None),
            CMD_IMPORT => self.open_dialog(Dialog::Import),
            CMD_SETTINGS => self.open_dialog(Dialog::Settings),
            CMD_CHART_SETTINGS => self.open_dialog(Dialog::ChartSettings),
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
            CMD_DRAW_DELETE_ALL => self.remove_all_drawings(),
            CMD_DRAW_EDIT_TEXT => self.open_drawing_text_editor(),
            CMD_DRAW_PROPERTIES => self.open_drawing_properties(),
            CMD_DRAW_FAVOURITE => self.toggle_drawing_favourite(),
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
                    if *widget == ids::symbol_search_input() {
                        // Escape in the search field closes the popup on the first press
                        // (the toolkit reverts the buffer and emits TextCancelled).
                        if self.data.symbol_search.open {
                            self.close_symbol_search();
                        }
                    } else {
                        self.handle_text_changed(*widget, text);
                    }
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
                UiAction::SliderChanged { id: widget, value } => {
                    self.handle_slider(*widget, *value);
                }
                UiAction::ListSelected { id: widget, index }
                    if *widget == ids::symbol_search_list() =>
                {
                    if self.data.symbol_search.open && *index < self.data.symbol_search.rows.len() {
                        self.data.symbol_search.selected = *index;
                    }
                }
                UiAction::ListItemActivated { id: widget, index }
                    if *widget == ids::symbol_search_list() =>
                {
                    self.symbol_search_activate(*index);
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
                    if *modal == ids::dlg_chart_color_picker() {
                        // Done/Esc/X on the picker keeps the already-previewed colour and
                        // returns to the Chart settings dialog underneath.
                        self.close_color_picker();
                    } else if *modal == ids::symbol_search_modal() {
                        self.close_symbol_search();
                    } else if self.data.dialog.map(Dialog::modal_id) == Some(*modal) {
                        // Esc, the close button and scrim clicks on Chart settings cancel the
                        // preview (the snapshot taken on open is restored).
                        self.close_dialog();
                    }
                }
                UiAction::MenuClosed(owner) if *owner == ids::chart_context_menu() => {
                    self.data.context_menu = None;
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
                UiAction::TabSelected { id, index } if *id == ids::chart_settings_tabs() => {
                    self.set_chart_settings_tab(*index);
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
        for index in 0..self.data.visible_panes() {
            if widget == ids::pane_symbol(index) {
                if self.data.active_index() != index {
                    self.set_active_pane(index);
                }
                self.open_symbol_search(None);
                return;
            }
        }
        if widget == ids::top_palette() {
            self.ui.open_command_palette();
        } else if widget == ids::top_settings() {
            self.open_dialog(Dialog::Settings);
        } else if widget == ids::top_chart_settings() || widget == ids::settings_chart_settings() {
            self.open_dialog(Dialog::ChartSettings);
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
        } else if widget == ids::chart_settings_reset() {
            self.reset_chart_settings();
        } else if widget == ids::chart_settings_ok() {
            self.commit_chart_settings();
        } else if widget == ids::chart_settings_cancel() {
            self.close_dialog();
        } else if let Some(field) = ChartColorField::ALL
            .into_iter()
            .find(|field| widget == ids::chart_color_button(field.key()))
        {
            self.open_color_picker(field);
        } else if widget == ids::chart_picker_done() {
            self.close_color_picker();
        } else if widget == ids::chart_picker_default() {
            self.picker_use_theme_default();
        } else if let Some(index) =
            (0..PRESET_COLORS.len()).find(|index| widget == ids::chart_picker_preset(*index))
        {
            self.apply_picker_preset(index);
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
        } else if widget == ids::tick_count_apply() {
            self.apply_tick_count();
        } else if widget == ids::tick_count_cancel() {
            self.close_dialog();
        } else if widget == ids::rail_undo() {
            self.undo();
        } else if widget == ids::rail_redo() {
            self.redo();
        } else if widget == ids::rail_delete() {
            self.delete_selected_drawings();
        } else if widget == ids::ctx_delete_drawing() {
            self.delete_context_menu_drawing();
        } else if widget == ids::ctx_remove_all_drawings() {
            self.remove_all_drawings();
        } else if widget == ids::ctx_drawing_properties() {
            self.open_context_menu_drawing_properties();
        } else if widget == ids::ctx_toggle_lock_drawing() {
            self.toggle_lock_context_menu_drawing();
        } else if widget == ids::ctx_hide_drawing() {
            self.hide_context_menu_drawing();
        } else if widget == ids::drawing_prop_apply() {
            self.apply_drawing_properties();
        } else if widget == ids::drawing_prop_cancel() {
            self.close_dialog();
        } else if widget == ids::drawing_prop_delete() {
            self.delete_drawing_from_properties();
        } else if !(self.try_alert_row_click(widget)
            || self.try_study_row_click(widget)
            || self.try_indicator_menu_click(widget)
            || self.try_tool_rail_click(widget)
            || self.try_drawing_property_click(widget)
            || self.try_drawing_toolbar_click(widget))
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

    fn try_drawing_toolbar_click(&mut self, widget: Id) -> bool {
        let favourites = self.data.settings.drawing_favourites.clone();
        for (index, tool) in favourites.iter().enumerate() {
            if widget == ids::drawing_toolbar_tool(index) {
                self.set_active_drawing_tool(*tool);
                return true;
            }
        }
        false
    }

    fn try_drawing_property_click(&mut self, widget: Id) -> bool {
        for (index, preset) in crate::state::DRAWING_COLOR_PRESETS.iter().enumerate() {
            if widget == ids::drawing_prop_color_preset(index) {
                if let Some(form) = self.data.drawing_properties.as_mut() {
                    form.color = crate::chart_settings::format_hex_color(*preset);
                    form.error = None;
                }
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
        for (toggle_id, which) in [
            (ids::chart_settings_grid(), ChartToggle::Grid),
            (ids::chart_settings_crosshair(), ChartToggle::Crosshair),
            (ids::chart_settings_price_scale(), ChartToggle::PriceScale),
            (ids::chart_settings_time_scale(), ChartToggle::TimeScale),
            (ids::chart_settings_price_line(), ChartToggle::PriceLine),
            (ids::chart_settings_countdown(), ChartToggle::Countdown),
            (ids::chart_settings_status_ohlc(), ChartToggle::StatusOhlc),
            (
                ids::chart_settings_watermark_visible(),
                ChartToggle::Watermark,
            ),
            (ids::chart_settings_body_up(), ChartToggle::BodyUp),
            (ids::chart_settings_body_down(), ChartToggle::BodyDown),
            (ids::chart_settings_border_up(), ChartToggle::BorderUp),
            (ids::chart_settings_border_down(), ChartToggle::BorderDown),
            (ids::chart_settings_wick_up(), ChartToggle::WickUp),
            (ids::chart_settings_wick_down(), ChartToggle::WickDown),
        ] {
            if widget == toggle_id {
                self.set_chart_toggle(which, value);
                return;
            }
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
            self.toggle_rail_hide(value);
        } else if widget == ids::rail_lock() {
            self.toggle_rail_lock(value);
        } else if widget == ids::drawing_prop_lock() {
            if let Some(form) = self.data.drawing_properties.as_mut() {
                form.locked = value;
            }
        } else if widget == ids::drawing_prop_visible() {
            if let Some(form) = self.data.drawing_properties.as_mut() {
                form.visible = value;
            }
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
        if widget == ids::symbol_search_input() {
            if self.data.symbol_search.open {
                self.symbol_search_set_query(text.to_owned());
            }
        } else if widget == ids::top_search() {
            self.data.search_text = text.to_owned();
            let venue = self.data.panes[self.data.active_index()]
                .config
                .venue
                .clone();
            self.ensure_symbol_catalog(&venue, false, false);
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
        } else if widget == ids::drawing_prop_color() {
            if let Some(form) = self.data.drawing_properties.as_mut() {
                form.color = text.to_owned();
                form.error = None;
            }
        } else if widget == ids::drawing_prop_opacity() {
            if let Some(form) = self.data.drawing_properties.as_mut() {
                form.opacity = text.to_owned();
                form.error = None;
            }
        } else if widget == ids::drawing_prop_width() {
            if let Some(form) = self.data.drawing_properties.as_mut() {
                form.width = text.to_owned();
                form.error = None;
            }
        } else if widget == ids::drawing_prop_text() {
            if let Some(form) = self.data.drawing_properties.as_mut() {
                form.text = text.to_owned();
                form.error = None;
            }

        } else if widget == ids::tick_count_input() {
            self.data.tick_count_draft = text.to_owned();
            self.data.tick_count_error = None;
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
        } else if widget == ids::chart_picker_hex_input() {
            self.apply_picker_hex(text);
        } else if widget == ids::chart_settings_watermark_text() {
            self.apply_chart_watermark_text(text);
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
        if widget == ids::symbol_search_input() {
            let selected = self.data.symbol_search.selected;
            self.symbol_search_activate(selected);
        } else if widget == ids::top_search() {
            // An empty/whitespace search has nothing to select: keep the active symbol
            // instead of jumping to the first ranked catalog entry.
            if self.data.search_text.trim().is_empty() {
                return;
            }
            let venue = self.data.panes[self.data.active_index()]
                .config
                .venue
                .clone();
            self.ensure_symbol_catalog(&venue, false, false);
            if let Some(symbol) = ui_shell::top_symbol_options(&self.data, &self.data.search_text)
                .symbols
                .first()
                .cloned()
            {
                let index = self.data.active_index();
                self.set_pane_symbol_impl(index, &symbol, "Change symbol");
                self.clear_search();
            }
        } else if widget == ids::drawing_text_input() {
            self.apply_drawing_text();
        } else if widget == ids::drawing_prop_color()
            || widget == ids::drawing_prop_opacity()
            || widget == ids::drawing_prop_width()
            || widget == ids::drawing_prop_text()
        {
            self.apply_drawing_properties();

        } else if widget == ids::tick_count_input() {
            self.apply_tick_count();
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
            let view = ui_shell::top_symbol_options(&self.data, &self.data.search_text);
            if let Some(symbol) = view.symbols.get(index).cloned() {
                self.set_pane_symbol_impl(pane_index, &symbol, "Change symbol");
                self.clear_search();
            } else if view.status_row == Some(index) {
                // The status row retries a failed catalog or forces a refresh.
                let venue = self.data.panes[pane_index].config.venue.clone();
                let _ = self.refresh_symbol_catalog(&venue);
            }
        } else if widget == ids::symbol_search_source() {
            let source = if index == 0 {
                None
            } else {
                self.data
                    .venue_catalog
                    .get(index - 1)
                    .map(|info| info.code.clone())
            };
            self.set_symbol_search_source(source);
        } else if widget == ids::symbol_search_market() {
            let market = if index == 0 {
                None
            } else {
                self.data.symbol_search.market_types.get(index - 1).copied()
            };
            self.set_symbol_search_market(market);
        } else if widget == ids::drawing_prop_line_style() {
            if let Some(form) = self.data.drawing_properties.as_mut() {
                form.line_style = index.min(ochart_engine::LineStyle::ALL.len().saturating_sub(1));
                form.error = None;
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
            if index == crate::ui_shell::TF_CUSTOM_INDEX {
                self.open_tick_count_dialog();
            } else if let Some(timeframe) = crate::ui_shell::timeframe_for_dropdown_index(index) {
                let pane_index = self.data.active_index();
                self.set_pane_timeframe_impl(pane_index, timeframe, "Change timeframe");
            }
        } else if widget == ids::status_timezone() || widget == ids::settings_timezone() {
            if let Some(zone) = TimeZone::available().get(index).copied() {
                self.set_timezone(zone);
            }
        } else if widget == ids::chart_settings_timezone() {
            if let Some(zone) = TimeZone::available().get(index).copied() {
                self.preview_chart_timezone(zone);
            }
        } else if widget == ids::chart_settings_bg_mode() {
            if let Some(mode) = BackgroundMode::ALL.get(index).copied() {
                self.edit_chart_preview(|chart| chart.background_mode = mode);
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

    /// Opens the Custom tick bar size dialog prefilled with the active tick bar size (or 10).
    pub(crate) fn open_tick_count_dialog(&mut self) {
        let pane = &self.data.panes[self.data.active_index()];
        let draft = pane
            .config
            .timeframe
            .tick_count()
            .map(|count| count.to_string())
            .unwrap_or_else(|| String::from("10"));
        self.data.tick_count_draft = draft;
        self.data.tick_count_error = None;
        self.open_dialog(Dialog::TickCount);
    }

    /// Validates and applies the Custom tick bar size dialog draft (1..=1,000,000 trades per
    /// bar on a live venue pane with a trade feed). Invalid input keeps the dialog open with
    /// an explicit error message.
    pub(crate) fn apply_tick_count(&mut self) {
        let trimmed = self.data.tick_count_draft.trim();
        let parsed = if !trimmed.is_empty() && trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
            trimmed.parse::<u32>().ok().and_then(Timeframe::ticks)
        } else {
            None
        };
        let Some(timeframe) = parsed else {
            self.data.tick_count_error = Some(String::from(
                "Enter a whole number of trades per bar from 1 to 1,000,000.",
            ));
            return;
        };
        let pane_index = self.data.active_index();
        let Some(pane) = self.data.panes.get(pane_index) else {
            return;
        };
        let venue = pane.config.venue.clone();
        let is_live = !pane.config.is_dataset()
            && !venue.eq_ignore_ascii_case(DEMO_VENUE)
            && !venue.eq_ignore_ascii_case(crate::state::DATASET_VENUE);
        if !is_live {
            self.data.tick_count_error = Some(String::from(
                "Tick bars need a live venue trade feed. Select a live venue pane (Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid or Deribit).",
            ));
            return;
        }
        let valid = pane.config.series_key().map(|current| {
            SeriesKey::new(current.venue(), current.symbol(), timeframe)
                .ok()
                .is_some_and(|key| {
                    self.adapter_provider
                        .adapter(&venue)
                        .is_some_and(|adapter| adapter.validate_series(&key).is_ok())
                })
        });
        if valid == Some(false) {
            let note = self
                .adapter_provider
                .adapter(&venue)
                .map(|adapter| adapter.descriptor().trade_history_note().to_owned())
                .unwrap_or_default();
            self.data.tick_count_error = Some(format!(
                "{venue} cannot build {} tick bars. {note}",
                timeframe.code()
            ));
            return;
        }
        self.data.tick_count_error = None;
        self.data.tick_count_draft.clear();
        if self.data.dialog == Some(Dialog::TickCount) {
            self.data.dialog = None;
        }
        self.set_pane_timeframe_impl(pane_index, timeframe, "Change timeframe");
    }

    fn handle_slider(&mut self, widget: Id, value: f32) {
        if !value.is_finite() {
            return;
        }
        if widget == ids::chart_picker_opacity_slider() {
            self.set_picker_opacity(value);
        }
    }

    fn handle_numeric(&mut self, widget: Id, value: f64) {
        if !value.is_finite() {
            return;
        }
        if widget == ids::chart_picker_opacity_input() {
            self.set_picker_opacity(value as f32);
        } else if widget == ids::settings_swarm_workers() {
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

    // ----- drawings ------------------------------------------------------------------------

    // ----- import --------------------------------------------------------------------------

    // ----- exports and workspace transfer --------------------------------------------------
}

impl App {
    // ----- alerts dialog and rule editor ---------------------------------------------------

    // ----- replay actions -------------------------------------------------------------------

    // ----- live venue selection -------------------------------------------------------------
}

/// Target hint used by browse clicks (kept simple; fields are updated by the caller).
pub(crate) enum ExportTarget {
    Png,
    Csv,
    WorkspaceExport,
}
