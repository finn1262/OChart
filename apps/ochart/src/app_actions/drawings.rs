//! Drawing operations on the active pane: tool selection, selection, clipboard,
//! duplicate/delete, lock/hide, z-order and text edits.

use super::*;

impl App {
    pub(crate) fn set_active_drawing_tool(&mut self, tool: DrawingTool) {
        let pane = self.data.active_index();
        self.data.panes[pane].chart.set_drawing_tool(tool);
        self.drawing_drag = None;
        self.interaction_pane = None;
        self.data.drawing_text_target = None;
    }

    fn selected_ids(&self) -> Vec<ochart_engine::DrawingId> {
        let pane = self.data.active_index();
        let chart = &self.data.panes[pane].chart;
        let mut ids: Vec<ochart_engine::DrawingId> = self
            .data
            .selected_drawings
            .iter()
            .copied()
            .filter(|id| chart.drawing(*id).is_some())
            .collect();
        if let Some(primary) = chart.selection
            && chart.drawing(primary).is_some()
            && !ids.contains(&primary)
        {
            ids.push(primary);
        }
        ids
    }

    fn set_selected_ids(&mut self, ids: Vec<ochart_engine::DrawingId>) {
        let pane = self.data.active_index();
        let primary = ids.last().copied();
        self.data.selected_drawings = ids;
        let _ = self.data.panes[pane].chart.select_drawing(primary);
    }

    pub(crate) fn copy_selected_drawings(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        let copied = drawings_ui::copy_drawings(&self.data.panes[pane].chart, &ids);
        if copied.is_empty() {
            self.push_toast(
                StatusKind::Info,
                "Nothing to copy",
                "Select a drawing on the active pane first.",
                None,
            );
            return;
        }
        let count = copied.len();
        self.data.drawing_clipboard = copied;
        self.push_toast(
            StatusKind::Info,
            "Drawings copied",
            format!("{count} drawing(s) copied."),
            None,
        );
    }

    pub(crate) fn cut_selected_drawings(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        let copied = drawings_ui::copy_drawings(&self.data.panes[pane].chart, &ids);
        if copied.is_empty() {
            return;
        }
        self.data.drawing_clipboard = copied;
        let before = self.capture_edit();
        for id in &ids {
            self.data.panes[pane].chart.delete_drawing(*id);
        }
        self.data.selected_drawings.clear();
        self.record_edit("Cut drawings", before);
    }

    pub(crate) fn paste_drawings_clipboard(&mut self) {
        if self.data.drawing_clipboard.is_empty() {
            return;
        }
        let pane = self.data.active_index();
        let before = self.capture_edit();
        let step = drawings_ui::pane_bar_step_ms(&self.data.panes[pane]);
        let clipboard = self.data.drawing_clipboard.clone();
        let created =
            drawings_ui::paste_drawings(&mut self.data.panes[pane].chart, &clipboard, step);
        if created.is_empty() {
            return;
        }
        self.set_selected_ids(created);
        self.record_edit("Paste drawings", before);
    }

    pub(crate) fn duplicate_selected_drawings(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let created = drawings_ui::duplicate_drawings(&mut self.data.panes[pane].chart, &ids);
        if created.is_empty() {
            return;
        }
        self.set_selected_ids(created);
        self.record_edit("Duplicate drawings", before);
    }

    pub(crate) fn delete_selected_drawings(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let mut removed = 0usize;
        for id in &ids {
            if self.data.panes[pane].chart.delete_drawing(*id).is_some() {
                removed += 1;
            }
        }
        if removed == 0 {
            return;
        }
        self.data.selected_drawings.clear();
        self.record_edit("Delete drawings", before);
        self.push_toast(
            StatusKind::Info,
            "Drawing deleted",
            format!("{removed} drawing(s) removed from the active pane."),
            None,
        );
    }

    /// Deletes the drawing targeted by the open chart context menu (the drawing selected by
    /// the right-click), independent of any later selection change elsewhere.
    pub(crate) fn delete_context_menu_drawing(&mut self) {
        let Some(menu) = self.data.context_menu.take() else {
            return;
        };
        let pane = self.data.active_index();
        if menu.pane != pane {
            return;
        }
        let Some(target) = menu.target else {
            return;
        };
        if self.data.panes[pane].chart.drawing(target).is_none() {
            return;
        }
        self.data.selected_drawings = vec![target];
        let _ = self.data.panes[pane].chart.select_drawing(Some(target));
        self.delete_selected_drawings();
    }

    /// Removes every drawing on the active pane as one undoable edit (context menu or palette
    /// command `drawing.delete_all`). Locked and hidden drawings are removed too; undo restores
    /// the whole set with its original ids, flags and z-order.
    pub(crate) fn remove_all_drawings(&mut self) {
        self.data.context_menu = None;
        let pane = self.data.active_index();
        let removed = self.data.panes[pane].chart.drawings.len();
        if removed == 0 {
            return;
        }
        let before = self.capture_edit();
        self.data.panes[pane].chart.restore_drawings(Vec::new());
        self.data.selected_drawings.clear();
        self.drawing_drag = None;
        self.interaction_pane = None;
        self.record_edit("Remove all drawings", before);
        self.push_toast(
            StatusKind::Info,
            "All drawings removed",
            format!("{removed} drawing(s) removed from the active pane."),
            Some((ids::toast_action_undo(), String::from("Undo"))),
        );
    }

    pub(crate) fn toggle_lock_selected_drawings(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let mut changed = false;
        for id in ids {
            if let Some(drawing) = chart.drawing(id) {
                let locked = drawing.locked;
                if chart.set_drawing_locked(id, !locked) {
                    changed = true;
                }
            }
        }
        if changed {
            self.record_edit("Lock/unlock drawings", before);
        }
    }

    pub(crate) fn unlock_all_drawings(&mut self) {
        let pane = self.data.active_index();
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let ids: Vec<_> = chart
            .drawings
            .iter()
            .filter(|drawing| drawing.locked)
            .map(|drawing| drawing.id)
            .collect();
        let mut changed = false;
        for id in ids {
            changed |= chart.set_drawing_locked(id, false);
        }
        if changed {
            self.record_edit("Unlock all drawings", before);
        }
    }

    pub(crate) fn hide_selected_drawings(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let mut changed = false;
        for id in &ids {
            if let Some(drawing) = chart.drawing(*id)
                && drawing.visible
                && chart.set_drawing_visible(*id, false)
            {
                changed = true;
            }
        }
        if changed {
            self.data.selected_drawings.clear();
            let _ = self.data.panes[pane].chart.select_drawing(None);
            self.record_edit("Hide drawings", before);
        }
    }

    pub(crate) fn show_all_drawings(&mut self) {
        let pane = self.data.active_index();
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let ids: Vec<_> = chart
            .drawings
            .iter()
            .filter(|drawing| !drawing.visible)
            .map(|drawing| drawing.id)
            .collect();
        let mut changed = false;
        for id in ids {
            changed |= chart.set_drawing_visible(id, true);
        }
        if changed {
            self.record_edit("Show drawings", before);
        }
    }

    pub(crate) fn reorder_selected_drawings(&mut self, front: bool) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let order_changed = chart.snapshot_drawings();
        if front {
            for id in &ids {
                chart.bring_to_front(*id);
            }
        } else {
            for id in ids.iter().rev() {
                chart.send_to_back(*id);
            }
        }
        let after = chart.snapshot_drawings();
        if after != order_changed {
            self.record_edit(
                if front {
                    "Bring drawings to front"
                } else {
                    "Send drawings to back"
                },
                before,
            );
        }
    }

    pub(crate) fn step_selected_drawings(&mut self, raise: bool) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let mut changed = false;
        if raise {
            for id in ids.iter().rev() {
                changed |= chart.raise_drawing(*id);
            }
        } else {
            for id in ids.iter() {
                changed |= chart.lower_drawing(*id);
            }
        }
        if changed {
            self.record_edit(
                if raise {
                    "Raise drawing"
                } else {
                    "Lower drawing"
                },
                before,
            );
        }
    }

    pub(crate) fn open_drawing_text_editor(&mut self) {
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        let target = ids.iter().find_map(|id| {
            self.data.panes[pane]
                .chart
                .drawing(*id)
                .filter(|drawing| drawing.tool == DrawingTool::Text)
                .map(|drawing| (drawing.id, drawing.text.clone()))
        });
        match target {
            Some((id, text)) => {
                self.data.drawing_text_draft = text.unwrap_or_else(|| String::from("Text"));
                self.data.drawing_text_target = Some((pane, id));
                self.data.dialog = Some(Dialog::DrawingText);
            }
            None => {
                self.push_toast(
                    StatusKind::Info,
                    "Text drawing",
                    "Select a Text drawing on the active pane to edit its text.",
                    None,
                );
            }
        }
    }

    pub(crate) fn apply_drawing_text(&mut self) {
        let Some((pane, id)) = self.data.drawing_text_target.take() else {
            self.close_dialog();
            return;
        };
        let cleaned = drawings_ui::sanitize_drawing_text(&self.data.drawing_text_draft);
        let before = self.capture_edit();
        let changed = self
            .data
            .panes
            .get_mut(pane)
            .is_some_and(|pane| pane.chart.set_drawing_text(id, cleaned));
        if changed {
            self.record_edit("Edit drawing text", before);
        }
        self.data.drawing_text_draft.clear();
        if self.data.dialog == Some(Dialog::DrawingText) {
            self.data.dialog = None;
        }
    }
}
