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
