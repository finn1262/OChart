//! Widget identifiers shared by the shell renderer, dialog renderer, event handling and tests.

use ochart_ui::Id;

/// Returns the id with suffix `name` derived from `base`.
pub fn child(base: Id, name: &str) -> Id {
    base.child(name)
}

/// Top bar widget ids.
pub fn top_search() -> Id {
    ochart_ui::id("top.search")
}
/// Top bar symbol dropdown.
pub fn top_symbol() -> Id {
    ochart_ui::id("top.symbol")
}
/// Top bar timeframe dropdown.
pub fn top_timeframe() -> Id {
    ochart_ui::id("top.timeframe")
}
/// Top bar indicator menu button.
pub fn top_indicator() -> Id {
    ochart_ui::id("top.indicator")
}
/// Top bar layout menu button.
pub fn top_layout() -> Id {
    ochart_ui::id("top.layout")
}
/// Top bar Replay button.
pub fn top_replay() -> Id {
    ochart_ui::id("top.replay")
}
/// Top bar Alerts button.
pub fn top_alerts() -> Id {
    ochart_ui::id("top.alerts")
}
/// Top bar Settings icon button.
pub fn top_settings() -> Id {
    ochart_ui::id("top.settings")
}
/// Top bar command palette icon button.
pub fn top_palette() -> Id {
    ochart_ui::id("top.palette")
}
/// Layout menu item for a single pane.
pub fn layout_single() -> Id {
    ochart_ui::id("top.layout.single")
}
/// Layout menu item for two vertical panes.
pub fn layout_vertical() -> Id {
    ochart_ui::id("top.layout.vertical")
}
/// Layout menu item for two horizontal panes.
pub fn layout_horizontal() -> Id {
    ochart_ui::id("top.layout.horizontal")
}
/// Layout menu item for the four-pane grid.
pub fn layout_grid() -> Id {
    ochart_ui::id("top.layout.grid")
}

/// Watchlist panel ids.
pub fn wl_frame() -> Id {
    ochart_ui::id("wl.frame")
}
/// Watchlist add-candidate dropdown.
pub fn wl_candidate() -> Id {
    ochart_ui::id("wl.candidate")
}
/// Watchlist Add button.
pub fn wl_add() -> Id {
    ochart_ui::id("wl.add")
}
/// Watchlist Remove button.
pub fn wl_remove() -> Id {
    ochart_ui::id("wl.remove")
}
/// Watchlist virtual list.
pub fn wl_list() -> Id {
    ochart_ui::id("wl.list")
}
/// Watchlist empty-state container.
pub fn wl_empty() -> Id {
    ochart_ui::id("wl.empty")
}

/// Right tool rail ids by tool index (0 = Select, 1..=8 drawing tools).
pub fn rail_tool(index: usize) -> Id {
    ochart_ui::id(&format!("rail.tool.{index}"))
}
/// Rail magnet toggle.
pub fn rail_magnet() -> Id {
    ochart_ui::id("rail.magnet")
}
/// Rail hide-drawings toggle.
pub fn rail_hide() -> Id {
    ochart_ui::id("rail.hide")
}
/// Rail lock-drawings toggle.
pub fn rail_lock() -> Id {
    ochart_ui::id("rail.lock")
}
/// Rail undo button.
pub fn rail_undo() -> Id {
    ochart_ui::id("rail.undo")
}
/// Rail redo button.
pub fn rail_redo() -> Id {
    ochart_ui::id("rail.redo")
}
/// Rail delete button.
pub fn rail_delete() -> Id {
    ochart_ui::id("rail.delete")
}

/// Status strip container.
pub fn status_bar() -> Id {
    ochart_ui::id("status.bar")
}
/// Status strip timezone dropdown.
pub fn status_timezone() -> Id {
    ochart_ui::id("status.timezone")
}
/// Status strip recovery indicator.
pub fn status_recovered() -> Id {
    ochart_ui::id("status.recovered")
}

/// Recovery notice banner container.
pub fn notice_banner() -> Id {
    ochart_ui::id("notice.banner")
}
/// Recovery notice details button.
pub fn notice_details() -> Id {
    ochart_ui::id("notice.details")
}
/// Recovery notice dismiss button.
pub fn notice_dismiss() -> Id {
    ochart_ui::id("notice.dismiss")
}

/// Pane area id for slot `index`.
pub fn pane(index: usize) -> Id {
    ochart_ui::id(&format!("pane.{index}"))
}
/// Pane header id for slot `index`.
pub fn pane_header(index: usize) -> Id {
    pane(index).child("header")
}
/// Pane body custom marker id for slot `index`.
pub fn pane_body(index: usize) -> Id {
    pane(index).child("body")
}
/// Pane retry button id for slot `index`.
pub fn pane_retry(index: usize) -> Id {
    pane(index).child("retry")
}

/// Settings dialog ids.
pub fn dlg_settings() -> Id {
    ochart_ui::id("dlg.settings")
}
/// Settings theme dropdown.
pub fn settings_theme() -> Id {
    ochart_ui::id("settings.theme")
}
/// Settings timezone dropdown.
pub fn settings_timezone() -> Id {
    ochart_ui::id("settings.timezone")
}
/// Settings magnet toggle.
pub fn settings_magnet() -> Id {
    ochart_ui::id("settings.magnet")
}
/// Settings reduced-motion toggle.
pub fn settings_reduced_motion() -> Id {
    ochart_ui::id("settings.reduced_motion")
}
/// Settings sound toggle.
pub fn settings_sound() -> Id {
    ochart_ui::id("settings.sound")
}
/// Settings local-webhook opt-in toggle.
pub fn settings_webhook() -> Id {
    ochart_ui::id("settings.webhook")
}
/// Settings swarm workers numeric input.
pub fn settings_swarm_workers() -> Id {
    ochart_ui::id("settings.swarm_workers")
}
/// Settings swarm budget numeric input.
pub fn settings_swarm_budget() -> Id {
    ochart_ui::id("settings.swarm_budget")
}
/// Settings done button.
pub fn settings_done() -> Id {
    ochart_ui::id("settings.done")
}

/// About dialog ids.
pub fn dlg_about() -> Id {
    ochart_ui::id("dlg.about")
}
/// About copy-diagnostics button.
pub fn about_copy() -> Id {
    ochart_ui::id("about.copy")
}
/// About close button.
pub fn about_close() -> Id {
    ochart_ui::id("about.close")
}

/// Import dialog ids.
pub fn dlg_import() -> Id {
    ochart_ui::id("dlg.import")
}
/// Import file path text input.
pub fn import_path() -> Id {
    ochart_ui::id("import.path")
}
/// Import browse button.
pub fn import_browse() -> Id {
    ochart_ui::id("import.browse")
}
/// Import format dropdown.
pub fn import_format() -> Id {
    ochart_ui::id("import.format")
}
/// Import dataset name text input.
pub fn import_dataset() -> Id {
    ochart_ui::id("import.dataset")
}
/// Import run button.
pub fn import_run() -> Id {
    ochart_ui::id("import.run")
}
/// Import cancel / back button.
pub fn import_cancel() -> Id {
    ochart_ui::id("import.cancel")
}
/// Import close button.
pub fn import_close() -> Id {
    ochart_ui::id("import.close")
}

/// Alerts placeholder dialog ids.
pub fn dlg_alerts() -> Id {
    ochart_ui::id("dlg.alerts")
}
/// Alerts dialog close button.
pub fn alerts_close() -> Id {
    ochart_ui::id("alerts.close")
}

/// Recovery dialog ids.
pub fn dlg_recovery() -> Id {
    ochart_ui::id("dlg.recovery")
}
/// Recovery dialog close button.
pub fn recovery_close() -> Id {
    ochart_ui::id("recovery.close")
}

/// Toast action id for the Undo action.
pub fn toast_action_undo() -> Id {
    ochart_ui::id("toast.action.undo")
}

/// Returns the dismiss action id of a toast.
pub fn toast_dismiss(toast: Id) -> Id {
    toast.child("dismiss")
}

/// Toast id for a monotonic counter.
pub fn toast(counter: u64) -> Id {
    ochart_ui::id(&format!("toast.{counter}"))
}

/// Top bar Studies button.
pub fn top_studies() -> Id {
    ochart_ui::id("top.studies")
}
/// Top bar Export button.
pub fn top_export() -> Id {
    ochart_ui::id("top.export")
}

/// Indicator menu item for built-in study `key`.
pub fn indicator_item(key: &str) -> Id {
    ochart_ui::id(&format!("top.indicator.{key}"))
}

/// Studies panel modal id.
pub fn dlg_studies() -> Id {
    ochart_ui::id("dlg.studies")
}
/// Studies panel add-study dropdown.
pub fn studies_add_dropdown() -> Id {
    ochart_ui::id("studies.add.dropdown")
}
/// Studies panel Add study button.
pub fn studies_add() -> Id {
    ochart_ui::id("studies.add")
}
/// Studies panel Diagnostics button.
pub fn studies_diag() -> Id {
    ochart_ui::id("studies.diag")
}
/// Studies panel Done button.
pub fn studies_done() -> Id {
    ochart_ui::id("studies.done")
}
/// Studies panel row move-up button.
pub fn studies_row_up(index: usize) -> Id {
    ochart_ui::id(&format!("studies.row.{index}.up"))
}
/// Studies panel row move-down button.
pub fn studies_row_down(index: usize) -> Id {
    ochart_ui::id(&format!("studies.row.{index}.down"))
}
/// Studies panel row settings button.
pub fn studies_row_settings(index: usize) -> Id {
    ochart_ui::id(&format!("studies.row.{index}.settings"))
}
/// Studies panel row remove button.
pub fn studies_row_remove(index: usize) -> Id {
    ochart_ui::id(&format!("studies.row.{index}.remove"))
}

/// Study settings editor modal id.
pub fn dlg_study_settings() -> Id {
    ochart_ui::id("dlg.study_settings")
}
/// Study settings editor input/toggle/dropdown id for an input id.
pub fn study_editor_input(input_id: &str) -> Id {
    ochart_ui::id(&format!("study.editor.input.{input_id}"))
}
/// Study settings editor Apply button.
pub fn study_editor_apply() -> Id {
    ochart_ui::id("study.editor.apply")
}
/// Study settings editor Reset to defaults button.
pub fn study_editor_reset() -> Id {
    ochart_ui::id("study.editor.reset")
}
/// Study settings editor Cancel button.
pub fn study_editor_cancel() -> Id {
    ochart_ui::id("study.editor.cancel")
}

/// Compute diagnostics modal id.
pub fn dlg_diagnostics() -> Id {
    ochart_ui::id("dlg.diagnostics")
}
/// Diagnostics Close button.
pub fn diagnostics_close() -> Id {
    ochart_ui::id("diagnostics.close")
}
/// Diagnostics Run comparison button.
pub fn diagnostics_compare() -> Id {
    ochart_ui::id("diagnostics.compare")
}
/// Diagnostics compute-swarm toggle.
pub fn diagnostics_swarm_toggle() -> Id {
    ochart_ui::id("diagnostics.swarm")
}

/// Export and import modal id.
pub fn dlg_export() -> Id {
    ochart_ui::id("dlg.export")
}
/// Export modal Close button.
pub fn export_close() -> Id {
    ochart_ui::id("export.close")
}
/// Export PNG path input.
pub fn export_png_path() -> Id {
    ochart_ui::id("export.png.path")
}
/// Export PNG browse button.
pub fn export_png_browse() -> Id {
    ochart_ui::id("export.png.browse")
}
/// Export PNG 2x scale toggle.
pub fn export_png_scale2x() -> Id {
    ochart_ui::id("export.png.scale2x")
}
/// Export PNG include-drawings toggle.
pub fn export_png_drawings() -> Id {
    ochart_ui::id("export.png.drawings")
}
/// Export PNG run button.
pub fn export_png_run() -> Id {
    ochart_ui::id("export.png.run")
}
/// Export CSV path input.
pub fn export_csv_path() -> Id {
    ochart_ui::id("export.csv.path")
}
/// Export CSV browse button.
pub fn export_csv_browse() -> Id {
    ochart_ui::id("export.csv.browse")
}
/// Export CSV run button.
pub fn export_csv_run() -> Id {
    ochart_ui::id("export.csv.run")
}
/// Export workspace path input.
pub fn export_ws_path() -> Id {
    ochart_ui::id("export.ws.path")
}
/// Export workspace browse button.
pub fn export_ws_browse() -> Id {
    ochart_ui::id("export.ws.browse")
}
/// Export workspace run button.
pub fn export_ws_run() -> Id {
    ochart_ui::id("export.ws.run")
}
/// Import workspace path input.
pub fn export_import_path() -> Id {
    ochart_ui::id("export.import.path")
}
/// Import workspace browse button.
pub fn export_import_browse() -> Id {
    ochart_ui::id("export.import.browse")
}
/// Import workspace mode dropdown.
pub fn export_import_mode() -> Id {
    ochart_ui::id("export.import.mode")
}
/// Import workspace run/parse button.
pub fn export_import_run() -> Id {
    ochart_ui::id("export.import.run")
}

/// Workspace import confirmation modal id.
pub fn dlg_ws_import() -> Id {
    ochart_ui::id("dlg.ws_import")
}
/// Workspace import Confirm button.
pub fn ws_import_confirm() -> Id {
    ochart_ui::id("ws_import.confirm")
}
/// Workspace import Cancel button.
pub fn ws_import_cancel() -> Id {
    ochart_ui::id("ws_import.cancel")
}

/// Import dialog timestamp unit dropdown.
pub fn import_unit() -> Id {
    ochart_ui::id("import.unit")
}
/// Import dialog duplicate policy dropdown.
pub fn import_dup_policy() -> Id {
    ochart_ui::id("import.duplicates")
}
/// Import dialog optional column map field (0 = time, 1 = open, 2 = high, 3 = low, 4 = close, 5 = volume).
pub fn import_map_field(index: usize) -> Id {
    ochart_ui::id(&format!("import.map.{index}"))
}
/// Import dialog Preview button.
pub fn import_preview() -> Id {
    ochart_ui::id("import.preview")
}
/// Import dialog Open in active pane button.
pub fn import_open() -> Id {
    ochart_ui::id("import.open")
}

/// Drawing text editor modal id.
pub fn dlg_drawing_text() -> Id {
    ochart_ui::id("dlg.drawing_text")
}
/// Drawing text input.
pub fn drawing_text_input() -> Id {
    ochart_ui::id("drawing.text.input")
}
/// Drawing text Apply button.
pub fn drawing_text_apply() -> Id {
    ochart_ui::id("drawing.text.apply")
}
/// Drawing text Cancel button.
pub fn drawing_text_cancel() -> Id {
    ochart_ui::id("drawing.text.cancel")
}

/// Settings compute-swarm execution toggle.
pub fn settings_study_swarm() -> Id {
    ochart_ui::id("settings.study_swarm")
}
/// Settings 2x PNG export toggle.
pub fn settings_export_scale() -> Id {
    ochart_ui::id("settings.export_scale")
}
/// Settings include-drawings PNG export toggle.
pub fn settings_export_drawings() -> Id {
    ochart_ui::id("settings.export_drawings")
}

// ----- alerts, notifications and replay ids ---------------------------------------------

/// Top bar notification center button.
pub fn top_notifications() -> Id {
    ochart_ui::id("top.notifications")
}
/// Top bar venue picker dropdown.
pub fn top_venue() -> Id {
    ochart_ui::id("top.venue")
}
/// Alert editor modal id.
pub fn dlg_alert_editor() -> Id {
    ochart_ui::id("dlg.alert_editor")
}
/// Alert editor series picker.
pub fn alert_editor_series() -> Id {
    ochart_ui::id("alert.editor.series")
}
/// Alert editor trigger level input.
pub fn alert_editor_level() -> Id {
    ochart_ui::id("alert.editor.level")
}
/// Alert editor direction dropdown.
pub fn alert_editor_direction() -> Id {
    ochart_ui::id("alert.editor.direction")
}
/// Alert editor trigger mode dropdown.
pub fn alert_editor_mode() -> Id {
    ochart_ui::id("alert.editor.mode")
}
/// Alert editor missed-bar policy dropdown.
pub fn alert_editor_missed() -> Id {
    ochart_ui::id("alert.editor.missed")
}
/// Alert editor sound toggle.
pub fn alert_editor_sound() -> Id {
    ochart_ui::id("alert.editor.sound")
}
/// Alert editor webhook URL input.
pub fn alert_editor_webhook_url() -> Id {
    ochart_ui::id("alert.editor.webhook_url")
}
/// Alert editor webhook secret input (moved to DPAPI storage on save; never persisted in plaintext).
pub fn alert_editor_webhook_secret() -> Id {
    ochart_ui::id("alert.editor.webhook_secret")
}
/// Alert editor Save button.
pub fn alert_editor_save() -> Id {
    ochart_ui::id("alert.editor.save")
}
/// Alert editor Cancel button.
pub fn alert_editor_cancel() -> Id {
    ochart_ui::id("alert.editor.cancel")
}
/// Alert editor Delete button.
pub fn alert_editor_delete() -> Id {
    ochart_ui::id("alert.editor.delete")
}
/// Alerts dialog New rule button.
pub fn alerts_new() -> Id {
    ochart_ui::id("alerts.new")
}
/// Alerts dialog History button.
pub fn alerts_history() -> Id {
    ochart_ui::id("alerts.history")
}
/// Alerts dialog Notifications button.
pub fn alerts_notifications() -> Id {
    ochart_ui::id("alerts.notifications")
}
/// Alerts dialog tab strip.
pub fn alerts_tabs() -> Id {
    ochart_ui::id("alerts.tabs")
}
/// Alerts dialog rules tab body.
pub fn alerts_rules_tab() -> Id {
    ochart_ui::id("alerts.tab.rules")
}
/// Alerts dialog history tab body.
pub fn alerts_history_tab() -> Id {
    ochart_ui::id("alerts.tab.history")
}
/// Alerts dialog notifications tab body.
pub fn alerts_notifications_tab() -> Id {
    ochart_ui::id("alerts.tab.notifications")
}
/// Alerts dialog rule list container.
pub fn alerts_list() -> Id {
    ochart_ui::id("alerts.list")
}
/// Enable/disable toggle for rule `rule_id`.
pub fn alert_enable(rule_id: &str) -> Id {
    alerts_list().child(&format!("enable:{rule_id}"))
}
/// Edit button for rule `rule_id`.
pub fn alert_edit(rule_id: &str) -> Id {
    alerts_list().child(&format!("edit:{rule_id}"))
}
/// Delete button for rule `rule_id`.
pub fn alert_delete(rule_id: &str) -> Id {
    alerts_list().child(&format!("delete:{rule_id}"))
}
/// Re-arm button for an exhausted once rule `rule_id`.
pub fn alert_rearm(rule_id: &str) -> Id {
    alerts_list().child(&format!("rearm:{rule_id}"))
}
/// Clear history log button.
pub fn alert_history_clear() -> Id {
    ochart_ui::id("alerts.history.clear")
}
/// Mark all notifications read button.
pub fn notifications_read_all() -> Id {
    ochart_ui::id("notifications.read_all")
}
/// Clear notifications button.
pub fn notifications_clear() -> Id {
    ochart_ui::id("notifications.clear")
}
/// Notification list container.
pub fn notifications_list() -> Id {
    ochart_ui::id("notifications.list")
}
/// Replay start modal id.
pub fn dlg_replay_start() -> Id {
    ochart_ui::id("dlg.replay_start")
}
/// Replay start mode dropdown.
pub fn replay_start_mode() -> Id {
    ochart_ui::id("replay.start.mode")
}
/// Replay start date/bar input.
pub fn replay_start_input() -> Id {
    ochart_ui::id("replay.start.input")
}
/// Replay start Begin button.
pub fn replay_start_begin() -> Id {
    ochart_ui::id("replay.start.begin")
}
/// Replay start Cancel button.
pub fn replay_start_cancel() -> Id {
    ochart_ui::id("replay.start.cancel")
}
/// Active replay control bar container.
pub fn replay_bar() -> Id {
    ochart_ui::id("replay.bar")
}
/// Replay play/pause button.
pub fn replay_play_pause() -> Id {
    ochart_ui::id("replay.play_pause")
}
/// Replay step-forward button.
pub fn replay_step() -> Id {
    ochart_ui::id("replay.step")
}
/// Replay step-back button.
pub fn replay_step_back() -> Id {
    ochart_ui::id("replay.step_back")
}
/// Replay speed dropdown.
pub fn replay_speed() -> Id {
    ochart_ui::id("replay.speed")
}
/// Replay jump-to-date input.
pub fn replay_jump_input() -> Id {
    ochart_ui::id("replay.jump.input")
}
/// Replay jump-go button.
pub fn replay_jump_go() -> Id {
    ochart_ui::id("replay.jump.go")
}
/// Replay exit button.
pub fn replay_exit() -> Id {
    ochart_ui::id("replay.exit")
}
/// Capacity label for the Alerts dialog rule list.
pub fn alerts_count() -> Id {
    ochart_ui::id("alerts.count")
}
/// Alert editor series caption showing the selected series label.
pub fn replay_cursor_label() -> Id {
    ochart_ui::id("replay.cursor")
}
/// Replay buffering indicator.
pub fn replay_buffering() -> Id {
    ochart_ui::id("replay.buffering")
}

/// Toast action that opens the notification center.
pub fn toast_action_notifications() -> Id {
    ochart_ui::id("toast.action.notifications")
}

/// Retry button shown in the header of a pane whose live feed is OFFLINE after exhausting
/// reconnect attempts.
pub fn pane_feed_retry(index: usize) -> Id {
    pane_header(index).child("feed_retry")
}
