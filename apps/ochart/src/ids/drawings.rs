//! Right tool rail and drawing text editor ids.

use super::*;

/// Right tool rail ids by tool index (0 = Select, 1..=13 drawing tools in `DrawingTool::ALL`
/// order).
pub fn rail_tool(index: usize) -> Id {
    ochart_ui::id(&format!("rail.tool.{index}"))
}

/// Floating favourites toolbar container id.
pub fn drawing_toolbar() -> Id {
    ochart_ui::id("drawing.toolbar")
}

/// Floating favourites toolbar drag handle button.
pub fn drawing_toolbar_handle() -> Id {
    ochart_ui::id("drawing.toolbar.handle")
}

/// Floating favourites toolbar tool button for favourite slot `index`.
pub fn drawing_toolbar_tool(index: usize) -> Id {
    ochart_ui::id(&format!("drawing.toolbar.tool.{index}"))
}

/// Drawing properties dialog modal id (must match `Dialog::DrawingProperties::modal_id`).
pub fn dlg_drawing_properties() -> Id {
    ochart_ui::id("dlg.drawing_properties")
}

/// Drawing properties colour hex text input.
pub fn drawing_prop_color() -> Id {
    ochart_ui::id("drawing.prop.color")
}

/// Drawing properties colour preset button `index`.
pub fn drawing_prop_color_preset(index: usize) -> Id {
    ochart_ui::id(&format!("drawing.prop.preset.{index}"))
}

/// Drawing properties opacity (percent) text input.
pub fn drawing_prop_opacity() -> Id {
    ochart_ui::id("drawing.prop.opacity")
}

/// Drawing properties stroke width text input.
pub fn drawing_prop_width() -> Id {
    ochart_ui::id("drawing.prop.width")
}

/// Drawing properties line style dropdown.
pub fn drawing_prop_line_style() -> Id {
    ochart_ui::id("drawing.prop.line_style")
}

/// Drawing properties per-drawing lock toggle.
pub fn drawing_prop_lock() -> Id {
    ochart_ui::id("drawing.prop.lock")
}

/// Drawing properties per-drawing visibility toggle (label "Visible").
pub fn drawing_prop_visible() -> Id {
    ochart_ui::id("drawing.prop.visible")
}

/// Drawing properties text input (Text drawings only).
pub fn drawing_prop_text() -> Id {
    ochart_ui::id("drawing.prop.text")
}

/// Drawing properties Apply button.
pub fn drawing_prop_apply() -> Id {
    ochart_ui::id("drawing.prop.apply")
}

/// Drawing properties Cancel button.
pub fn drawing_prop_cancel() -> Id {
    ochart_ui::id("drawing.prop.cancel")
}

/// Drawing properties Delete button.
pub fn drawing_prop_delete() -> Id {
    ochart_ui::id("drawing.prop.delete")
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

/// Context menu item: open the selected drawing's properties dialog.
pub fn ctx_drawing_properties() -> Id {
    ochart_ui::id("ctx.chart.properties")
}

/// Context menu item: toggle lock on the targeted drawing.
pub fn ctx_toggle_lock_drawing() -> Id {
    ochart_ui::id("ctx.chart.lock")
}

/// Context menu item: hide the targeted drawing.
pub fn ctx_hide_drawing() -> Id {
    ochart_ui::id("ctx.chart.hide")
}

/// Price-axis right-click context menu id.
pub fn price_scale_context_menu() -> Id {
    ochart_ui::id("ctx.price_scale")
}

/// Context menu item: auto-fit the price scale to visible data.
pub fn ctx_price_auto() -> Id {
    ochart_ui::id("ctx.price_scale.auto")
}

/// Context menu item: invert the price scale (Alt+I).
pub fn ctx_price_invert() -> Id {
    ochart_ui::id("ctx.price_scale.invert")
}

/// Context menu item: regular price scale.
pub fn ctx_price_regular() -> Id {
    ochart_ui::id("ctx.price_scale.regular")
}

/// Context menu item: percentage price scale (Alt+P).
pub fn ctx_price_percent() -> Id {
    ochart_ui::id("ctx.price_scale.percent")
}

/// Context menu item: price scale indexed to 100.
pub fn ctx_price_indexed() -> Id {
    ochart_ui::id("ctx.price_scale.indexed")
}

/// Context menu item: logarithmic price scale (Alt+L).
pub fn ctx_price_log() -> Id {
    ochart_ui::id("ctx.price_scale.log")
}

/// Context menu item: open Chart settings on the Scales and lines tab.
pub fn ctx_price_labels_lines() -> Id {
    ochart_ui::id("ctx.price_scale.labels_lines")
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
