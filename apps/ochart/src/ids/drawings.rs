//! Right tool rail and drawing text editor ids.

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

/// Context menu item: lock the price-to-bar-width ratio (P1-10).
pub fn ctx_price_lock_bar_ratio() -> Id {
    ochart_ui::id("ctx.price_scale.lock_bar_ratio")
}

/// Context menu item: move the price scale to the left / right (P1-10).
pub fn ctx_price_move_left() -> Id {
    ochart_ui::id("ctx.price_scale.move_left")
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

use ochart_engine::{DrawingId, DrawingTool, MagnetMode, ToolCategory};
use ochart_ui::{Id, id};

/// Left-rail icon button activating the default tool of `category`.
pub fn category_tool(category: ToolCategory) -> Id {
    id(&format!("rail.category.{category:?}"))
}

/// Left-rail `>` arrow button opening the flyout of `category`.
pub fn category_flyout(category: ToolCategory) -> Id {
    id(&format!("rail.category.{category:?}.flyout"))
}

/// Context-menu owner for the `category` tool flyout.
pub fn category_flyout_menu(category: ToolCategory) -> Id {
    id(&format!("flyout.category.{category:?}"))
}

/// Flyout menu item activating `tool` inside `category`.
pub fn category_flyout_tool(category: ToolCategory, tool: DrawingTool) -> Id {
    id(&format!(
        "flyout.category.{category:?}.tool.{}",
        tool.storage_id()
    ))
}

/// Left-rail Magnets `>` arrow button.
pub fn rail_magnets() -> Id {
    id("rail.magnets")
}

/// Magnets flyout owner.
pub fn magnets_menu() -> Id {
    id("flyout.magnets")
}

/// Magnets flyout item selecting `mode`.
pub fn magnet_mode(mode: MagnetMode) -> Id {
    id(&format!("flyout.magnets.{mode:?}"))
}

/// Magnets flyout "Snap to indicators" toggle item.
pub fn magnet_snap_indicators() -> Id {
    id("flyout.magnets.snap_indicators")
}

/// Left-rail Keep drawing toggle.
pub fn rail_keep_drawing() -> Id {
    id("rail.keep_drawing")
}

/// Left-rail Lock `>` arrow button.
pub fn rail_lock_flyout() -> Id {
    id("rail.lock_flyout")
}

/// Lock flyout owner.
pub fn lock_menu() -> Id {
    id("flyout.lock")
}

/// Lock flyout: Lock/Unlock drawings.
pub fn lock_drawings() -> Id {
    id("flyout.lock.drawings")
}

/// Lock flyout: Lock indicators (v1 note).
pub fn lock_indicators() -> Id {
    id("flyout.lock.indicators")
}

/// Lock flyout: Lock all.
pub fn lock_all() -> Id {
    id("flyout.lock.all")
}

/// Left-rail Hide `>` arrow button.
pub fn rail_hide_flyout() -> Id {
    id("rail.hide_flyout")
}

/// Hide flyout owner.
pub fn hide_menu() -> Id {
    id("flyout.hide")
}

/// Hide flyout: Hide/Show drawings.
pub fn hide_drawings_item() -> Id {
    id("flyout.hide.drawings")
}

/// Hide flyout: Hide indicators.
pub fn hide_indicators() -> Id {
    id("flyout.hide.indicators")
}

/// Hide flyout: Hide positions and orders.
pub fn hide_positions_and_orders() -> Id {
    id("flyout.hide.positions_and_orders")
}

/// Hide flyout: Hide all.
pub fn hide_all() -> Id {
    id("flyout.hide.all")
}

/// Left-rail Remove objects `>` arrow button.
pub fn rail_remove_flyout() -> Id {
    id("rail.remove_flyout")
}

/// Remove objects flyout owner.
pub fn remove_menu() -> Id {
    id("flyout.remove")
}

/// Remove objects flyout: remove drawings (with count).
pub fn remove_drawings() -> Id {
    id("flyout.remove.drawings")
}

/// Remove objects flyout: remove indicators (with count).
pub fn remove_indicators() -> Id {
    id("flyout.remove.indicators")
}

/// Remove objects flyout: remove both.
pub fn remove_both() -> Id {
    id("flyout.remove.both")
}

/// Remove objects flyout: "Always remove locked drawings" checkbox.
pub fn remove_locked_checkbox() -> Id {
    id("flyout.remove.always_locked")
}

/// Left-rail Object tree panel toggle.
pub fn rail_object_tree() -> Id {
    id("rail.object_tree")
}

/// Left-rail Zoom in (drag rectangle) utility.
pub fn rail_zoom_in_rect() -> Id {
    id("rail.zoom_in_rect")
}

/// Object tree / Data window right-side panel container.
pub fn object_tree_panel() -> Id {
    id("object_tree.panel")
}

/// Object tree / Data window tab strip.
pub fn object_tree_tabs() -> Id {
    id("object_tree.tabs")
}

/// Object tree "Create a group of drawings" header action.
pub fn object_tree_group() -> Id {
    id("object_tree.group")
}

/// Object tree "Clone, Copy" header action.
pub fn object_tree_clone() -> Id {
    id("object_tree.clone")
}

/// Object tree "Move to" header action.
pub fn object_tree_move_to() -> Id {
    id("object_tree.move_to")
}

/// Object tree "Manage layout drawings" header action.
pub fn object_tree_manage_layout() -> Id {
    id("object_tree.manage_layout")
}

/// Object tree row for drawing `drawing_id` on pane `pane`.
pub fn object_tree_row(pane: usize, drawing_id: DrawingId) -> Id {
    id(&format!("object_tree.row.{pane}.{}", drawing_id.raw()))
}

/// Object tree visibility (eye) button.
pub fn object_tree_visible(pane: usize, drawing_id: DrawingId) -> Id {
    id(&format!("object_tree.visible.{pane}.{}", drawing_id.raw()))
}

/// Object tree lock button.
pub fn object_tree_lock(pane: usize, drawing_id: DrawingId) -> Id {
    id(&format!("object_tree.lock.{pane}.{}", drawing_id.raw()))
}

/// Object tree delete button.
pub fn object_tree_delete(pane: usize, drawing_id: DrawingId) -> Id {
    id(&format!("object_tree.delete.{pane}.{}", drawing_id.raw()))
}

/// Object tree clone button.
pub fn object_tree_clone_row(pane: usize, drawing_id: DrawingId) -> Id {
    id(&format!(
        "object_tree.clone_row.{pane}.{}",
        drawing_id.raw()
    ))
}

/// Temporary Shift+click measure readout overlay.
pub fn temporary_measure_overlay() -> Id {
    id("overlay.temporary_measure")
}
/// Non-interactive category header inside a category flyout.
pub fn category_flyout_header(category: ToolCategory) -> Id {
    id(&format!("flyout.category.{category:?}.header"))
}

/// Magnets flyout explanatory note for indicator snapping.
pub fn magnets_indicators_note() -> Id {
    id("flyout.magnets.indicators_note")
}

/// Hide flyout "Sync drawings on all layouts" option.
pub fn sync_drawings() -> Id {
    id("flyout.hide.sync_drawings")
}
/// Object tree row select button.
pub fn object_tree_select(pane: usize, drawing_id: DrawingId) -> Id {
    id(&format!("object_tree.select.{pane}.{}", drawing_id.raw()))
}

/// Object tree header actions container.
pub fn object_tree_actions() -> Id {
    id("object_tree.actions")
}

/// Object tree scroll area.
pub fn object_tree_scroll() -> Id {
    id("object_tree.scroll")
}

/// Object tree rows container.
pub fn object_tree_rows() -> Id {
    id("object_tree.rows")
}

/// Cursor-mode vector overlay id.
pub fn cursor_mode_overlay() -> Id {
    id("overlay.cursor_mode")
}

/// Zoom-in rectangular selection preview id.
pub fn zoom_rect_preview() -> Id {
    id("overlay.zoom_rect")
}

/// Disabled note for indicator locking in v1.
pub fn lock_indicators_note() -> Id {
    id("flyout.lock.indicators_note")
}

/// Disabled note for orders in v1.
pub fn orders_note() -> Id {
    id("flyout.hide.orders_note")
}

/// Disabled note for cross-layout drawing sync in v1.
pub fn sync_drawings_note() -> Id {
    id("flyout.hide.sync_drawings_note")
}
