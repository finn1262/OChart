//! Command execution, UI action handling and feature operations (studies, drawings, exports,
//! imports, workspace transfer) for [`App`].

use std::path::PathBuf;
use std::sync::Arc;

use ochart_alerts::{AlertDirection, AlertMode, AlertRule, AlertSeriesKey, MissedPolicy};
use ochart_core::Timeframe;
use ochart_data::{ColumnMap, ImportOptions};
use ochart_engine::{DrawingTool, MagnetMode};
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
mod timeframe_menu;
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
        // Drawing tool and cursor-mode commands: "tool.<storage id>".
        if let Some(tool_id) = command.strip_prefix("tool.") {
            let tool = DrawingTool::from_storage_id(tool_id).unwrap_or(DrawingTool::Select);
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
            CMD_WATCHLIST_ADD => {
                let symbol = self.data.panes[self.data.active_index()]
                    .config
                    .symbol
                    .clone();
                if !self.add_watchlist_symbol(&symbol) {
                    self.push_toast(
                        StatusKind::Info,
                        "Watchlist",
                        if DEMO_SYMBOLS.contains(&symbol.as_str()) {
                            format!("{symbol} is already in the DEMO watchlist.")
                        } else {
                            String::from("The local watchlist tracks DEMO symbols only in v1.")
                        },
                        None,
                    );
                }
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
            CMD_DRAW_HIDE_ALL => self.toggle_hide_all_drawings(),
            CMD_DRAW_KEEP => self.set_keep_drawing(!self.data.settings.keep_drawing),
            CMD_OBJECT_TREE => self.set_object_tree_visible(!self.data.show_object_tree),
            CMD_MAGNETS => self.open_flyout(ids::magnets_menu(), ids::rail_magnets()),
            CMD_ZOOM_IN_RECT => self.arm_zoom_in_rect(),
            _ => return false,
        }
        let _ = now_ms;
        true
    }

    // ----- UI actions ----------------------------------------------------------------------

    pub(crate) fn handle_actions(&mut self, actions: &[UiAction], now_ms: i64) {
        // A menu item click and its `MenuClosed` can arrive in the same frame: defer clearing
        // the price-scale menu target until after clicks have been handled.
        let price_menu_closed = actions.iter().any(|action| {
            matches!(
                action,
                UiAction::MenuClosed(owner) if *owner == ids::price_scale_context_menu()
            )
        });
        for action in actions {
            if self.data.symbol_search.open && self.handle_symbol_search_action(action, now_ms) {
                continue;
            }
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
                UiAction::SliderChanged { id: widget, value } => {
                    self.handle_slider(*widget, *value);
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
                    } else if self.data.dialog.map(Dialog::modal_id) == Some(*modal) {
                        // Esc, the close button and scrim clicks on Chart settings cancel the
                        // preview (the snapshot taken on open is restored).
                        self.close_dialog();
                    }
                }
                UiAction::MenuClosed(owner) if *owner == ids::chart_context_menu() => {
                    self.data.context_menu = None;
                }
                UiAction::MenuClosed(owner) if *owner == ids::price_scale_context_menu() => {}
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
                UiAction::TabSelected { id, index } if *id == ids::object_tree_tabs() => {
                    self.data.object_tree_tab = *index;
                    self.mark_dirty();
                }
                _ => {}
            }
        }
        if price_menu_closed {
            self.data.price_scale_menu = None;
        }
        self.data.pending_jobs = self.feed.pending_jobs();
    }

    /// Applies a price-axis menu action to `pane` and closes the menu.
    fn apply_price_scale_menu_action(&mut self, pane: usize, action: impl FnOnce(&mut Chart)) {
        self.data.price_scale_menu = None;
        if let Some(pane) = self.data.panes.get_mut(pane) {
            action(&mut pane.chart);
            self.mark_dirty();
        }
        self.ui.close_popup();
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

    /// Consumes clicks on the P2 drawing UX flyouts, utilities and object tree.
    fn handle_drawing_ux_click(&mut self, widget: Id) -> bool {
        for category in ochart_engine::ToolCategory::ALL {
            if widget == ids::category_flyout(category) {
                self.open_flyout(ids::category_flyout_menu(category), widget);
                return true;
            }
            if widget == ids::category_tool(category) {
                self.set_active_drawing_tool(category.tools()[0]);
                return true;
            }
            for tool in category.tools() {
                if widget == ids::category_flyout_tool(category, *tool) {
                    self.set_active_drawing_tool(*tool);
                    self.ui.close_popup();
                    return true;
                }
            }
        }
        for mode in [MagnetMode::Off, MagnetMode::Weak, MagnetMode::Strong] {
            if widget == ids::magnet_mode(mode) {
                self.set_magnet_mode(mode);
                self.ui.close_popup();
                return true;
            }
        }
        if widget == ids::rail_magnets() {
            self.open_flyout(ids::magnets_menu(), widget);
        } else if widget == ids::rail_magnet() {
            self.set_magnet(!self.data.settings.magnet);
        } else if widget == ids::rail_keep_drawing() {
            self.set_keep_drawing(!self.data.settings.keep_drawing);
        } else if widget == ids::rail_lock_flyout() {
            self.open_flyout(ids::lock_menu(), widget);
        } else if widget == ids::rail_hide_flyout() {
            self.open_flyout(ids::hide_menu(), widget);
        } else if widget == ids::rail_remove_flyout() {
            self.open_flyout(ids::remove_menu(), widget);
        } else if widget == ids::rail_hide() {
            self.toggle_rail_hide(!crate::drawings_ui::rail_hide_active(&self.data));
        } else if widget == ids::rail_lock() {
            self.toggle_rail_lock(!crate::drawings_ui::rail_lock_active(&self.data));
        } else if widget == ids::remove_locked_checkbox() {
            self.data.settings.always_remove_locked = !self.data.settings.always_remove_locked;
            self.mark_dirty();
            return true; // keep the Remove objects flyout open
        } else if [
            ids::lock_drawings(),
            ids::lock_indicators(),
            ids::lock_all(),
        ]
        .contains(&widget)
        {
            self.apply_lock_flyout(widget);
        } else if [
            ids::hide_drawings_item(),
            ids::hide_indicators(),
            ids::hide_positions_and_orders(),
            ids::hide_all(),
            ids::sync_drawings(),
        ]
        .contains(&widget)
        {
            self.apply_hide_flyout(widget);
        } else if [
            ids::remove_drawings(),
            ids::remove_indicators(),
            ids::remove_both(),
        ]
        .contains(&widget)
        {
            self.apply_remove_flyout(widget);
        } else if widget == ids::rail_object_tree() {
            self.set_object_tree_visible(!self.data.show_object_tree);
        } else if widget == ids::rail_zoom_in_rect() {
            self.arm_zoom_in_rect();
        } else if widget == ids::object_tree_group() {
            self.create_drawing_group();
        } else if widget == ids::object_tree_clone() {
            self.duplicate_selected_drawings();
            self.copy_selected_drawings();
        } else if widget == ids::object_tree_move_to() {
            self.move_selected_to_next_pane();
        } else if widget == ids::object_tree_manage_layout() {
            let count = self.data.panes[self.data.active_index()]
                .chart
                .drawings
                .len();
            self.push_toast(
                StatusKind::Info,
                "Layout drawings",
                format!("{count} drawing(s) on this layout's active symbol."),
                None,
            );
        } else {
            return false;
        }
        true
    }

    fn handle_click(&mut self, widget: Id, now_ms: i64) {
        if self.handle_timeframe_menu_click(widget) || self.handle_drawing_ux_click(widget) {
            return;
        }
        for index in 0..self.data.visible_panes() {
            if widget == ids::pane_symbol(index) {
                if self.data.active_index() != index {
                    self.set_active_pane(index);
                }
                self.open_symbol_search(None);
                return;
            }
        }
        if widget == ids::top_ticker() {
            self.open_symbol_search(None);
        } else if widget == ids::top_palette() {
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
        } else if let Some(pane) = self.data.price_scale_menu.map(|menu| menu.pane)
            && widget == ids::ctx_price_auto()
        {
            self.apply_price_scale_menu_action(pane, |chart| {
                chart.panes[0].price_scale.enable_auto();
                chart.refresh_scales();
            });
        } else if let Some(pane) = self.data.price_scale_menu.map(|menu| menu.pane)
            && widget == ids::ctx_price_lock_bar_ratio()
        {
            self.apply_price_scale_menu_action(pane, |chart| {
                chart.toggle_price_bar_ratio_lock(0);
            });
        } else if let Some(pane) = self.data.price_scale_menu.map(|menu| menu.pane)
            && widget == ids::ctx_price_move_left()
        {
            self.apply_price_scale_menu_action(pane, |chart| {
                let on_left = chart.price_scale_on_left;
                chart.set_price_scale_on_left(!on_left);
            });
        } else if let Some(pane) = self.data.price_scale_menu.map(|menu| menu.pane)
            && widget == ids::ctx_price_invert()
        {
            self.apply_price_scale_menu_action(pane, |chart| {
                chart.toggle_invert_scale(0);
            });
        } else if let Some(pane) = self.data.price_scale_menu.map(|menu| menu.pane)
            && widget == ids::ctx_price_regular()
        {
            self.apply_price_scale_menu_action(pane, |chart| {
                chart.set_price_scale_mode(0, ochart_engine::PriceScaleMode::Regular);
            });
        } else if let Some(pane) = self.data.price_scale_menu.map(|menu| menu.pane)
            && widget == ids::ctx_price_percent()
        {
            self.apply_price_scale_menu_action(pane, |chart| {
                chart.set_price_scale_mode(0, ochart_engine::PriceScaleMode::Percent);
            });
        } else if let Some(pane) = self.data.price_scale_menu.map(|menu| menu.pane)
            && widget == ids::ctx_price_indexed()
        {
            self.apply_price_scale_menu_action(pane, |chart| {
                chart.set_price_scale_mode(0, ochart_engine::PriceScaleMode::IndexedTo100);
            });
        } else if let Some(pane) = self.data.price_scale_menu.map(|menu| menu.pane)
            && widget == ids::ctx_price_log()
        {
            self.apply_price_scale_menu_action(pane, |chart| {
                chart.toggle_log_scale(0);
            });
        } else if widget == ids::ctx_price_labels_lines() {
            self.data.price_scale_menu = None;
            self.ui.close_popup();
            self.open_dialog(Dialog::ChartSettings);
            self.set_chart_settings_tab(2); // Scales and lines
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
            || self.try_drawing_toolbar_click(widget)
            || self.try_object_tree_click(widget))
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

    /// Handles object tree row/button clicks.
    fn try_object_tree_click(&mut self, widget: Id) -> bool {
        for pane in 0..self.data.visible_panes() {
            let ids_vec: Vec<DrawingId> = self.data.panes[pane]
                .chart
                .drawings
                .iter()
                .map(|drawing| drawing.id)
                .collect();
            for id in ids_vec {
                if widget == ids::object_tree_select(pane, id) {
                    self.select_object_tree_row(pane, id, self.modifiers.ctrl);
                    return true;
                }
                if widget == ids::object_tree_row(pane, id) {
                    self.select_object_tree_row(pane, id, self.modifiers.ctrl);
                    return true;
                }
                if widget == ids::object_tree_visible(pane, id) {
                    self.toggle_object_tree_visible(pane, id);
                    return true;
                }
                if widget == ids::object_tree_lock(pane, id) {
                    self.toggle_object_tree_lock(pane, id);
                    return true;
                }
                if widget == ids::object_tree_delete(pane, id) {
                    self.delete_object_tree_row(pane, id);
                    return true;
                }
                if widget == ids::object_tree_clone_row(pane, id) {
                    self.clone_object_tree_row(pane, id);
                    return true;
                }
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
        if self.handle_timeframe_menu_toggle(widget, value) {
            return;
        }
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
        if widget == ids::rail_keep_drawing() {
            self.set_keep_drawing(value);
        } else if widget == ids::settings_magnet() || widget == ids::rail_magnet() {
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
        if self.handle_timeframe_menu_text(widget, text) {
            return;
        }
        if widget == ids::import_path() {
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

    fn handle_text_submitted(&mut self, widget: Id, _text: &str, now_ms: i64) {
        if widget == ids::tf_search_input() {
            self.apply_custom_interval();
            return;
        }
        if widget == ids::drawing_text_input() {
            self.apply_drawing_text();
        } else if widget == ids::drawing_prop_color()
            || widget == ids::drawing_prop_opacity()
            || widget == ids::drawing_prop_width()
            || widget == ids::drawing_prop_text()
        {
            self.apply_drawing_properties();
        } else if widget == ids::import_path() || widget == ids::import_dataset() {
            self.start_import(now_ms);
        } else if widget == ids::replay_start_input() {
            self.start_replay_from_dialog();
        } else if widget == ids::replay_jump_input() {
            self.do_replay_jump();
        }
    }

    fn handle_dropdown(&mut self, widget: Id, index: usize, _now_ms: i64) {
        if widget == ids::drawing_prop_line_style() {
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
