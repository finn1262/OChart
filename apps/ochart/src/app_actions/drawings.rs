//! Drawing operations on the active pane: tool selection, selection, clipboard,
//! duplicate/delete, lock/hide, z-order and text edits.

use super::*;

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
                self.data.panes[pane]
                    .chart
                    .set_drawing_tool(DrawingTool::Select);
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
        let (venue, symbol) = drawings_ui::pane_series_binding(&pane.config);
        let layout_id = self.data.layout_mode.layout_id().to_owned();
        let pane_id = format!("pane{index}");
        let drawings = pane.chart.snapshot_drawings();
        let fresh: Vec<ochart_storage::Drawing> = drawings
            .iter()
            .filter_map(|drawing| {
                drawings_ui::drawing_to_storage(index, &layout_id, &venue, &symbol, drawing)
            })
            .collect();
        self.data.inactive_drawings.retain(|record| {
            let same_pane = record.pane_id.as_deref() == Some(pane_id.as_str());
            let layout_ok = record.layout_id.as_deref().is_none_or(|id| id == layout_id);
            !(same_pane
                && layout_ok
                && drawings_ui::drawing_matches_series(record, &venue, &symbol))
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
        let (venue, symbol) = drawings_ui::pane_series_binding(&pane.config);
        let layout_id = self.data.layout_mode.layout_id().to_owned();
        let pane_id = format!("pane{index}");
        let mut restored = Vec::new();
        let mut skipped = 0usize;
        let mut keep = Vec::with_capacity(self.data.inactive_drawings.len());
        for record in std::mem::take(&mut self.data.inactive_drawings) {
            let same_pane = record.pane_id.as_deref() == Some(pane_id.as_str());
            let layout_ok = record.layout_id.as_deref().is_none_or(|id| id == layout_id);
            if same_pane
                && layout_ok
                && drawings_ui::drawing_matches_series(&record, &venue, &symbol)
            {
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
