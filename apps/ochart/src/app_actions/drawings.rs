//! Drawing operations on the active pane: tool selection, selection, clipboard,
//! duplicate/delete, lock/hide, z-order and text edits.

use super::*;
use ochart_engine::DataAnchor;

impl App {
    pub(crate) fn set_active_drawing_tool(&mut self, tool: DrawingTool) {
        let pane = self.data.active_index();
        // Activating the already-armed Path or Brush tool (for example pressing Enter while its
        // rail button still holds focus) finishes the pending preview instead of discarding it.
        if self.data.panes[pane].chart.drawing_tool == tool
            && (tool.is_path() || tool.is_brush())
            && self.data.panes[pane].chart.has_pending()
        {
            let before = self.capture_edit();
            if let Some(ochart_engine::ChartEvent::DrawingCreated(id)) =
                self.data.panes[pane].chart.finish_pending()
            {
                if !self.data.settings.keep_drawing {
                    self.data.panes[pane]
                        .chart
                        .set_drawing_tool(DrawingTool::Select);
                }
                self.data.selected_drawings = vec![id];
                self.drawing_drag = None;
                self.interaction_pane = None;
                self.data.drawing_text_target = None;
                self.record_edit("Create drawing", before);
                return;
            }
        }
        self.data.panes[pane].chart.set_drawing_tool(tool);
        self.drawing_drag = None;
        self.interaction_pane = None;
        self.data.drawing_text_target = None;
    }

    /// Moves the active pane's drawings into the inactive per-symbol store, bound to the pane's
    /// current `(venue, symbol)` and the active layout, then clears the pane chart.
    ///
    /// Existing inactive records for the same pane and series (including legacy unbound
    /// records) are replaced so switching symbols never duplicates or leaks drawings.
    pub(crate) fn stash_pane_drawings(&mut self, index: usize) {
        let Some(pane) = self.data.panes.get(index) else {
            return;
        };
        let binding = drawings_ui::pane_series_binding(&pane.config);
        let layout_id = self.data.layout_mode.layout_id().to_owned();
        let pane_id = format!("pane{index}");
        let drawings = pane.chart.snapshot_drawings();
        let fresh: Vec<ochart_storage::Drawing> = drawings
            .iter()
            .filter_map(|drawing| {
                drawings_ui::drawing_to_storage_binding(index, &layout_id, &binding, drawing)
            })
            .collect();
        self.data.inactive_drawings.retain(|record| {
            let same_pane = record.pane_id.as_deref() == Some(pane_id.as_str());
            let layout_ok = record.layout_id.as_deref().is_none_or(|id| id == layout_id);
            !(same_pane && layout_ok && binding.matches_record(record))
        });
        self.data.inactive_drawings.extend(fresh);
        if let Some(pane) = self.data.panes.get_mut(index) {
            pane.chart.restore_drawings(Vec::new());
            pane.chart.cancel_interaction();
            pane.chart.set_drawing_tool(DrawingTool::Select);
        }
        if index == self.data.active_index() {
            self.data.selected_drawings.clear();
        }
        self.drawing_drag = None;
        self.pending_ctrl_click = None;
        self.interaction_pane = None;
        if self
            .data
            .drawing_text_target
            .is_some_and(|(pane, _)| pane == index)
        {
            self.data.drawing_text_target = None;
            if self.data.dialog == Some(Dialog::DrawingText) {
                self.data.dialog = None;
            }
        }
    }

    /// Restores the inactive stored drawings bound to pane `index` and its current
    /// `(venue, symbol)` into the pane chart, removing the consumed records from the inactive
    /// store. Invalid records are skipped with a visible toast.
    pub(crate) fn load_pane_series_drawings(&mut self, index: usize) {
        let Some(pane) = self.data.panes.get(index) else {
            return;
        };
        let binding = drawings_ui::pane_series_binding(&pane.config);
        let layout_id = self.data.layout_mode.layout_id().to_owned();
        let pane_id = format!("pane{index}");
        let mut restored = Vec::new();
        let mut skipped = 0usize;
        let mut keep = Vec::with_capacity(self.data.inactive_drawings.len());
        for record in std::mem::take(&mut self.data.inactive_drawings) {
            let same_pane = record.pane_id.as_deref() == Some(pane_id.as_str());
            let layout_ok = record.layout_id.as_deref().is_none_or(|id| id == layout_id);
            if same_pane && layout_ok && binding.matches_record(&record) {
                match drawings_ui::storage_to_drawing(&record) {
                    Ok(mut drawing) => {
                        drawing.id = DrawingId::new(restored.len() as u64 + 1);
                        restored.push(drawing);
                    }
                    Err(_) => skipped += 1,
                }
            } else {
                keep.push(record);
            }
        }
        self.data.inactive_drawings = keep;
        if let Some(pane) = self.data.panes.get_mut(index) {
            pane.chart.restore_drawings(restored);
        }
        if skipped > 0 {
            self.push_error_toast(
                "Damaged drawings",
                format!("Skipped {skipped} invalid stored drawing(s) for this symbol."),
            );
        }
    }

    /// Opens the Drawing properties dialog for the primary selected drawing.
    pub(crate) fn open_drawing_properties(&mut self) {
        self.data.context_menu = None;
        let pane = self.data.active_index();
        // Prefer the primary selection (chart.selection) when several drawings are selected;
        // fall back to the first valid id in the multi-selection snapshot.
        let primary = self.data.panes[pane]
            .chart
            .selection
            .filter(|id| self.data.panes[pane].chart.drawing(*id).is_some());
        let target = primary.or_else(|| {
            self.selected_ids()
                .into_iter()
                .find(|id| self.data.panes[pane].chart.drawing(*id).is_some())
        });
        let Some(id) = target else {
            self.push_toast(
                StatusKind::Info,
                "Drawing properties",
                "Select a drawing on the active pane first.",
                None,
            );
            return;
        };
        let Some(drawing) = self.data.panes[pane].chart.drawing(id) else {
            return;
        };
        self.data.drawing_properties = Some(crate::state::DrawingPropertiesForm::from_drawing(
            pane, drawing,
        ));
        self.data.dialog = Some(Dialog::DrawingProperties);
    }

    /// Opens Drawing properties for the drawing targeted by the open chart context menu.
    pub(crate) fn open_context_menu_drawing_properties(&mut self) {
        let Some(menu) = self.data.context_menu.take() else {
            return;
        };
        let pane = menu.pane;
        if pane >= self.data.panes.len() {
            return;
        }
        if self.data.active_index() != pane {
            self.set_active_pane(pane);
        }
        if let Some(target) = menu.target
            && self.data.panes[pane].chart.drawing(target).is_some()
        {
            self.data.selected_drawings = vec![target];
            let _ = self.data.panes[pane].chart.select_drawing(Some(target));
        }
        self.open_drawing_properties();
    }

    /// Validates and applies the open Drawing properties draft as one undoable edit.
    pub(crate) fn apply_drawing_properties(&mut self) {
        let Some(form) = self.data.drawing_properties.clone() else {
            self.close_dialog();
            return;
        };
        let (color, opacity, width, line_style) = match form.parse_style() {
            Ok(parsed) => parsed,
            Err(message) => {
                if let Some(draft) = self.data.drawing_properties.as_mut() {
                    draft.error = Some(message);
                }
                return;
            }
        };
        let Some(existing) = self
            .data
            .panes
            .get(form.pane)
            .and_then(|pane| pane.chart.drawing(form.id))
            .cloned()
        else {
            self.data.drawing_properties = None;
            self.close_dialog();
            return;
        };
        let before = self.capture_edit();
        let mut style = existing.style.clone();
        style.color = Some(color);
        style.width = width;
        style.line_style = line_style;
        style.stroke_alpha = opacity;
        let mut changed = false;
        if let Some(pane) = self.data.panes.get_mut(form.pane) {
            let chart = &mut pane.chart;
            changed |= chart.set_drawing_style(form.id, style);
            changed |= chart.set_drawing_locked(form.id, form.locked);
            if form.visible != existing.visible {
                changed |= chart.set_drawing_visible(form.id, form.visible);
            }
            if form.edit_text {
                let cleaned = drawings_ui::sanitize_drawing_text(&form.text);
                changed |= chart.set_drawing_text(form.id, cleaned);
            }
        }
        if changed {
            self.record_edit("Edit drawing properties", before);
        }
        if !form.visible {
            self.data.selected_drawings.retain(|id| *id != form.id);
        } else if form.pane == self.data.active_index() && existing.visible {
            let _ = self
                .data
                .panes
                .get_mut(form.pane)
                .map(|pane| pane.chart.select_drawing(Some(form.id)));
        }
        self.data.drawing_properties = None;
        self.data.dialog = None;
    }

    /// Deletes the drawing edited by the Drawing properties dialog (undoable) and closes it.
    pub(crate) fn delete_drawing_from_properties(&mut self) {
        let Some(form) = self.data.drawing_properties.take() else {
            self.close_dialog();
            return;
        };
        self.data.dialog = None;
        if form.pane != self.data.active_index()
            || self.data.panes[form.pane].chart.drawing(form.id).is_none()
        {
            return;
        }
        self.data.selected_drawings = vec![form.id];
        let _ = self.data.panes[form.pane]
            .chart
            .select_drawing(Some(form.id));
        self.delete_selected_drawings();
    }

    /// Toggles the currently armed drawing tool in/out of the floating favourites toolbar.
    pub(crate) fn toggle_drawing_favourite(&mut self) {
        let pane = self.data.active_index();
        let tool = self.data.panes[pane].chart.drawing_tool;
        if !tool.is_drawing() {
            self.push_toast(
                StatusKind::Info,
                "Favourite tools",
                "Choose a drawing tool first, then press F4 or run this command to add or remove it from the favourites toolbar.",
                None,
            );
            return;
        }
        let existed = self.data.settings.drawing_favourites.contains(&tool);
        if existed {
            self.data
                .settings
                .drawing_favourites
                .retain(|candidate| *candidate != tool);
        } else {
            self.data.settings.drawing_favourites.push(tool);
        }
        self.mark_dirty();
        self.push_toast(
            StatusKind::Info,
            "Favourite tools",
            if existed {
                format!("{} removed from the favourites toolbar.", tool.label())
            } else {
                format!("{} added to the favourites toolbar.", tool.label())
            },
            None,
        );
    }

    /// Toggles lock on the drawing targeted by the open chart context menu.
    pub(crate) fn toggle_lock_context_menu_drawing(&mut self) {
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
        let Some(locked) = self.data.panes[pane]
            .chart
            .drawing(target)
            .map(|d| d.locked)
        else {
            return;
        };
        let before = self.capture_edit();
        if self.data.panes[pane]
            .chart
            .set_drawing_locked(target, !locked)
        {
            self.record_edit("Lock/unlock drawing", before);
        }
    }

    /// Hides the drawing targeted by the open chart context menu as one undoable edit.
    pub(crate) fn hide_context_menu_drawing(&mut self) {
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
        let before = self.capture_edit();
        if self.data.panes[pane]
            .chart
            .set_drawing_visible(target, false)
        {
            self.data.selected_drawings.retain(|id| *id != target);
            self.record_edit("Hide drawing", before);
        }
    }

    /// Rail HIDE toggle: hides the selected drawings (or every drawing when nothing is selected)
    /// when `hide` is true, otherwise shows them again. Selection is kept while hidden so a
    /// second click restores the same drawings.
    pub(crate) fn toggle_rail_hide(&mut self, hide: bool) {
        let targets = drawings_ui::rail_flag_targets(&self.data);
        if targets.is_empty() {
            self.data.hide_drawings = hide;
            return;
        }
        let before = self.capture_edit();
        let mut changed = false;
        for (pane, id) in &targets {
            if let Some(pane) = self.data.panes.get_mut(*pane) {
                changed |= pane.chart.set_drawing_visible(*id, !hide);
            }
        }
        if !hide && !self.data.selected_drawings.is_empty() {
            let pane = self.data.active_index();
            if let Some(primary) = self
                .data
                .selected_drawings
                .iter()
                .rev()
                .copied()
                .find(|id| {
                    self.data.panes[pane]
                        .chart
                        .drawing(*id)
                        .is_some_and(|d| d.visible)
                })
            {
                let _ = self.data.panes[pane].chart.select_drawing(Some(primary));
            }
        }
        if changed {
            self.record_edit(
                if hide {
                    "Hide drawings"
                } else {
                    "Show drawings"
                },
                before,
            );
        }
    }

    /// Rail LOCK toggle: locks the selected drawings (or every drawing when nothing is selected)
    /// when `lock` is true, otherwise unlocks them.
    pub(crate) fn toggle_rail_lock(&mut self, lock: bool) {
        let targets = drawings_ui::rail_flag_targets(&self.data);
        if targets.is_empty() {
            self.data.lock_drawings = lock;
            return;
        }
        let before = self.capture_edit();
        let mut changed = false;
        for (pane, id) in &targets {
            if let Some(pane) = self.data.panes.get_mut(*pane) {
                changed |= pane.chart.set_drawing_locked(*id, lock);
            }
        }
        if changed {
            let label = if lock {
                "Lock drawings"
            } else {
                "Unlock drawings"
            };
            self.record_edit(label, before);
        }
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

// ----- P2-20..P2-32 drawing UX -----------------------------------------------------------

impl App {
    /// Opens a declared flyout context menu anchored below `button`.
    pub(crate) fn open_flyout(&mut self, menu: Id, button: Id) {
        let dpi = self.viewport_dpi();
        let bounds = self
            .last_uia_tree
            .as_ref()
            .and_then(|tree| tree.node(button.raw()))
            .map(|node| node.bounds);
        let (x, y) = match bounds {
            Some(bounds) => (bounds.x / dpi, (bounds.y + bounds.height) / dpi),
            None => (12.0, 40.0),
        };
        self.ui.clear_focus();
        self.ui.open_context_menu(menu, x, y.max(0.0));
    }

    /// Arms the Zoom-in rectangular selection utility (P2-20).
    pub(crate) fn arm_zoom_in_rect(&mut self) {
        let pane = self.data.active_index();
        self.data.panes[pane]
            .chart
            .set_drawing_tool(DrawingTool::Select);
        self.data.temporary_measure = None;
        self.data.zoom_rect_armed = true;
        self.data.zoom_rect_press = None;
        self.drawing_drag = None;
        self.interaction_pane = None;
        self.push_toast(
            StatusKind::Info,
            "Zoom in",
            "Drag a rectangle over the plot to zoom to that time and price range.",
            None,
        );
    }

    /// Toggles visibility of all drawings on the active pane as one undoable edit (Ctrl+Alt+H).
    pub(crate) fn toggle_hide_all_drawings(&mut self) {
        let pane = self.data.active_index();
        let chart = &self.data.panes[pane].chart;
        let all_hidden = !chart.drawings.is_empty() && chart.drawings.iter().all(|d| !d.visible);
        self.set_drawings_visible_on_pane(pane, all_hidden);
    }

    /// Shows or hides every drawing on `pane`, recording one undoable edit.
    pub(crate) fn set_drawings_visible_on_pane(&mut self, pane: usize, visible: bool) {
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let mut changed = false;
        for drawing in &chart.drawings {
            if drawing.visible != visible {
                changed = true;
                break;
            }
        }
        if !changed {
            return;
        }
        let ids: Vec<DrawingId> = chart.drawings.iter().map(|d| d.id).collect();
        for id in ids {
            let _ = chart.set_drawing_visible(id, visible);
        }
        if !visible {
            self.data.selected_drawings.clear();
        }
        self.record_edit(
            if visible {
                "Show drawings"
            } else {
                "Hide drawings"
            },
            before,
        );
    }

    /// Locks or unlocks every drawing on `pane` as one undoable edit.
    pub(crate) fn set_drawings_locked_on_pane(&mut self, pane: usize, lock: bool) {
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        let ids: Vec<DrawingId> = chart.drawings.iter().map(|d| d.id).collect();
        let mut changed = false;
        for id in ids {
            changed |= chart.set_drawing_locked(id, lock);
        }
        if changed {
            self.record_edit(
                if lock {
                    "Lock drawings"
                } else {
                    "Unlock drawings"
                },
                before,
            );
        }
    }

    /// Smallest positive price increment visible in `pane`'s recent bars (1 min tick).
    fn pane_price_tick(&self, pane: usize) -> f64 {
        let runtime = &self.data.panes[pane];
        let start = runtime.bars.len().saturating_sub(120);
        let mut min_step = f64::INFINITY;
        let mut previous: Option<f64> = None;
        for bar in &runtime.bars[start..] {
            let close = bar.close();
            if let Some(prev) = previous {
                let diff = (close - prev).abs();
                if diff > 0.0 && diff.is_finite() {
                    min_step = min_step.min(diff);
                }
            }
            previous = Some(close);
        }
        if min_step.is_finite() && min_step > 0.0 {
            return min_step;
        }
        10f64.powi(-(runtime.price_decimals() as i32))
    }

    /// Nudges the selected drawings by `dx_bars` bars and `dy_ticks` price ticks (P2-30).
    pub(crate) fn nudge_selected_drawings(&mut self, dx_bars: i64, dy_ticks: i64) {
        if dx_bars == 0 && dy_ticks == 0 {
            return;
        }
        let pane = self.data.active_index();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let time_delta =
            dx_bars.saturating_mul(drawings_ui::pane_bar_step_ms(&self.data.panes[pane]));
        let price_delta = dy_ticks as f64 * self.pane_price_tick(pane);
        let chart = &mut self.data.panes[pane].chart;
        let mut changed = false;
        for id in ids {
            let Some(drawing) = chart.drawing(id) else {
                continue;
            };
            if drawing.locked {
                continue;
            }
            let anchors: Vec<DataAnchor> = drawing
                .anchors
                .iter()
                .map(|anchor| {
                    DataAnchor::new(
                        anchor.time.saturating_add(time_delta),
                        drawings_ui::stable_price(anchor.price + price_delta),
                    )
                })
                .collect();
            changed |= chart.set_drawing_anchors(id, anchors);
        }
        if changed {
            self.record_edit("Nudge drawing", before);
        }
    }

    /// Creates a named group from the currently selected drawings (P2-26).
    pub(crate) fn create_drawing_group(&mut self) {
        let pane = self.data.active_index();
        let ids = if self.data.object_tree_selected.len() >= 2 {
            self.data.object_tree_selected.clone()
        } else {
            self.selected_ids()
        };
        if ids.len() < 2 {
            self.push_toast(
                StatusKind::Info,
                "Create group",
                "Select at least two drawings in the object tree first.",
                None,
            );
            return;
        }
        let existing = self.data.panes[pane]
            .chart
            .drawings
            .iter()
            .filter_map(|drawing| drawing.param("group"))
            .filter_map(|name| {
                name.strip_prefix("Group ")
                    .and_then(|n| n.parse::<usize>().ok())
            })
            .max()
            .unwrap_or(0);
        let group = format!("Group {}", existing + 1);
        let before = self.capture_edit();
        let mut changed = false;
        for id in ids {
            if let Some(drawing) = self.data.panes[pane].chart.drawing(id) {
                let mut params = drawing.params.clone();
                params.insert("group".to_owned(), group.clone());
                changed |= self.data.panes[pane].chart.set_drawing_params(id, params);
            }
        }
        if changed {
            self.record_edit("Create drawing group", before);
            self.push_toast(StatusKind::Success, "Group created", group, None);
        }
    }

    /// Moves the object-tree selected drawings to the next visible pane (undoable).
    pub(crate) fn move_selected_to_next_pane(&mut self) {
        let from = self.data.active_index();
        let visible = self.data.visible_panes();
        if visible < 2 {
            self.push_toast(
                StatusKind::Info,
                "Move to",
                "Show at least two panes before moving drawings.",
                None,
            );
            return;
        }
        let to = (from + 1) % visible;
        let ids = if self.data.object_tree_selected.is_empty() {
            self.selected_ids()
        } else {
            self.data.object_tree_selected.clone()
        };
        if ids.is_empty() {
            return;
        }
        let before = self.capture_edit();
        let mut moved = Vec::new();
        for id in ids {
            if let Some(drawing) = self.data.panes[from].chart.drawing(id).cloned()
                && self.data.panes[from].chart.delete_drawing(id).is_some()
                && self.data.panes[to].chart.add_drawing(drawing).is_some()
            {
                moved.push(id);
            }
        }
        if !moved.is_empty() {
            self.data.selected_drawings.clear();
            self.data.object_tree_selected.clear();
            self.record_edit("Move drawings to pane", before);
        }
    }

    /// Selects one object-tree row, optionally adding to the tree multi-selection.
    pub(crate) fn select_object_tree_row(&mut self, pane: usize, id: DrawingId, additive: bool) {
        if pane != self.data.active_index() || self.data.panes[pane].chart.drawing(id).is_none() {
            return;
        }
        if additive {
            if self.data.object_tree_selected.contains(&id) {
                self.data
                    .object_tree_selected
                    .retain(|candidate| *candidate != id);
            } else {
                self.data.object_tree_selected.push(id);
            }
        } else {
            self.data.object_tree_selected = vec![id];
        }
        self.data.selected_drawings = self.data.object_tree_selected.clone();
        let _ = self.data.panes[pane]
            .chart
            .select_drawing(self.data.object_tree_selected.last().copied());
        self.drawing_drag = None;
        self.pending_ctrl_click = None;
    }

    /// Toggles a single drawing's visibility from the object tree (undoable).
    pub(crate) fn toggle_object_tree_visible(&mut self, pane: usize, id: DrawingId) {
        let Some(drawing) = self.data.panes.get(pane).and_then(|p| p.chart.drawing(id)) else {
            return;
        };
        let next = !drawing.visible;
        let before = self.capture_edit();
        if self.data.panes[pane].chart.set_drawing_visible(id, next) {
            if !next {
                self.data
                    .object_tree_selected
                    .retain(|candidate| *candidate != id);
                self.data
                    .selected_drawings
                    .retain(|candidate| *candidate != id);
            }
            self.record_edit("Toggle drawing visibility", before);
        }
    }

    /// Toggles a single drawing's lock from the object tree (undoable).
    pub(crate) fn toggle_object_tree_lock(&mut self, pane: usize, id: DrawingId) {
        let Some(drawing) = self.data.panes.get(pane).and_then(|p| p.chart.drawing(id)) else {
            return;
        };
        let next = !drawing.locked;
        let before = self.capture_edit();
        if self.data.panes[pane].chart.set_drawing_locked(id, next) {
            self.record_edit("Toggle drawing lock", before);
        }
    }

    /// Deletes one drawing from the object tree (undoable).
    pub(crate) fn delete_object_tree_row(&mut self, pane: usize, id: DrawingId) {
        if self
            .data
            .panes
            .get(pane)
            .and_then(|p| p.chart.drawing(id))
            .is_none()
        {
            return;
        }
        let before = self.capture_edit();
        if self.data.panes[pane].chart.delete_drawing(id).is_some() {
            self.data
                .object_tree_selected
                .retain(|candidate| *candidate != id);
            self.data
                .selected_drawings
                .retain(|candidate| *candidate != id);
            self.record_edit("Delete drawing", before);
        }
    }

    /// Clones one drawing from the object tree (undoable).
    pub(crate) fn clone_object_tree_row(&mut self, pane: usize, id: DrawingId) {
        if self
            .data
            .panes
            .get(pane)
            .and_then(|p| p.chart.drawing(id))
            .is_none()
        {
            return;
        }
        let before = self.capture_edit();
        if let Some(new_id) = self.data.panes[pane].chart.duplicate_drawing(id) {
            self.data.object_tree_selected = vec![new_id];
            self.data.selected_drawings = vec![new_id];
            self.record_edit("Clone drawing", before);
        }
    }

    /// Applies one Lock flyout action. Indicator locking is unavailable in v1 and its menu item
    /// is disabled; only drawings are lockable.
    pub(crate) fn apply_lock_flyout(&mut self, action: Id) {
        let pane = self.data.active_index();
        if action == ids::lock_drawings() || action == ids::lock_all() {
            let all_locked = self.data.panes[pane]
                .chart
                .drawings
                .iter()
                .all(|d| d.locked);
            self.set_drawings_locked_on_pane(pane, !all_locked);
        }
        self.ui.close_popup();
    }

    /// Applies one Hide flyout action. Indicator visibility is wired to `StudyInstance::visible`
    /// (undoable); cross-layout sync and order hiding are unavailable in v1 and disabled in the UI.
    pub(crate) fn apply_hide_flyout(&mut self, action: Id) {
        let pane = self.data.active_index();
        if action == ids::hide_drawings_item() {
            self.toggle_hide_all_drawings();
        } else if action == ids::hide_indicators() {
            let hide = !self.data.hide_indicators;
            self.set_indicators_visible_on_pane(pane, !hide);
            self.data.hide_indicators = hide;
            self.mark_dirty();
        } else if action == ids::hide_positions_and_orders() {
            self.data.hide_positions_and_orders = !self.data.hide_positions_and_orders;
            let hide = self.data.hide_positions_and_orders;
            let before = self.capture_edit();
            let chart = &mut self.data.panes[pane].chart;
            let ids: Vec<DrawingId> = chart
                .drawings
                .iter()
                .filter(|d| d.tool.is_position())
                .map(|d| d.id)
                .collect();
            let mut changed = false;
            for id in ids {
                changed |= chart.set_drawing_visible(id, !hide);
            }
            if changed {
                self.record_edit("Toggle positions visibility", before);
            }
        } else if action == ids::hide_all() {
            let drawings_hidden = self.data.panes[pane]
                .chart
                .drawings
                .iter()
                .all(|d| !d.visible);
            self.set_drawings_visible_on_pane(pane, !drawings_hidden);
            let hide = !self.data.hide_indicators;
            self.set_indicators_visible_on_pane(pane, !hide);
            self.data.hide_indicators = hide;
            self.mark_dirty();
        }
        self.ui.close_popup();
    }

    /// Shows or hides every study on `pane` as one undoable edit.
    pub(crate) fn set_indicators_visible_on_pane(&mut self, pane: usize, visible: bool) {
        let before = self.capture_edit();
        let mut changed = false;
        for study in &mut self.data.panes[pane].studies {
            if study.visible != visible {
                study.visible = visible;
                changed = true;
            }
        }
        if changed {
            self.record_edit(
                if visible {
                    "Show indicators"
                } else {
                    "Hide indicators"
                },
                before,
            );
            self.mark_dirty();
        }
    }
    /// Applies one Remove objects flyout action, respecting "Always remove locked drawings".
    pub(crate) fn apply_remove_flyout(&mut self, action: Id) {
        let pane = self.data.active_index();
        let remove_locked = self.data.settings.always_remove_locked;
        if action == ids::remove_drawings() || action == ids::remove_both() {
            let before = self.capture_edit();
            let chart = &mut self.data.panes[pane].chart;
            let count = chart.drawings.len();
            let ids: Vec<DrawingId> = chart
                .drawings
                .iter()
                .filter(|d| remove_locked || !d.locked)
                .map(|d| d.id)
                .collect();
            let mut removed = 0usize;
            for id in ids {
                if chart.delete_drawing(id).is_some() {
                    removed += 1;
                }
            }
            if removed > 0 {
                self.data.selected_drawings.clear();
                self.data.object_tree_selected.clear();
                self.record_edit("Remove drawings", before);
                self.push_toast(
                    StatusKind::Info,
                    "Objects removed",
                    format!("{removed} of {count} drawing(s) removed."),
                    Some((ids::toast_action_undo(), String::from("Undo"))),
                );
            }
        }
        if action == ids::remove_indicators() || action == ids::remove_both() {
            while !self.data.panes[pane].studies.is_empty() {
                self.remove_study(pane, 0);
            }
        }
        self.ui.close_popup();
    }
}
