//! Dialog ids for settings, about, import, recovery, diagnostics and workspace import confirm.

use super::*;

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

/// Recovery dialog ids.
pub fn dlg_recovery() -> Id {
    ochart_ui::id("dlg.recovery")
}

/// Recovery dialog close button.
pub fn recovery_close() -> Id {
    ochart_ui::id("recovery.close")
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

/// Custom tick bar size dialog modal id.
pub fn dlg_tick_count() -> Id {
    ochart_ui::id("dlg.tick_count")
}

/// Custom tick bar size numeric input.
pub fn tick_count_input() -> Id {
    ochart_ui::id("tick_count.input")
}

/// Custom tick bar size apply button.
pub fn tick_count_apply() -> Id {
    ochart_ui::id("tick_count.apply")
}

/// Custom tick bar size cancel button.
pub fn tick_count_cancel() -> Id {
    ochart_ui::id("tick_count.cancel")
}
