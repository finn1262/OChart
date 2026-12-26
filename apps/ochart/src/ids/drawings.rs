//! Right tool rail and drawing text editor ids.

use super::*;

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
