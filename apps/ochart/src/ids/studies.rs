//! Studies panel, study rows and study settings editor ids.

use super::*;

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
