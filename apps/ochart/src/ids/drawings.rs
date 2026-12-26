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

/// Chart right-click context menu id (declared with `UiFrame::context_menu`).
pub fn chart_context_menu() -> Id {
    ochart_ui::id("ctx.chart")
}

/// Context menu item: delete the drawing targeted by the right-click.
pub fn ctx_delete_drawing() -> Id {
    ochart_ui::id("ctx.chart.delete")
}

/// Context menu item: remove all drawings on the active pane.
pub fn ctx_remove_all_drawings() -> Id {
    ochart_ui::id("ctx.chart.remove_all")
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
