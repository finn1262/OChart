//! Chart pointer/keyboard routing, drawing interaction (selection, multi-select, drags,
//! pending previews, text tool) and display-list assembly with study legends.

use super::*;
use crate::state::DrawingContextMenu;
use crate::state::TemporaryMeasure;
use ochart_engine::{
    ChartEvent, DEFAULT_HIT_TOLERANCE, DataAnchor, HANDLE_HIT_TOLERANCE, hit_handle, hit_test,
};
use ochart_platform::MouseButton;
use ochart_render::Point;
use ochart_ui::UiAction;

/// Distance in logical pixels the pointer may move while Ctrl is held on a drawing before the
/// press stops being a Ctrl+click multi-selection toggle and becomes a snapped drag.
const CTRL_CLICK_DRAG_THRESHOLD_DIP: f32 = 3.0;

impl App {
    /// Stores the latest modifier snapshot and pushes the snap modifier state to every pane
    /// chart, then re-applies an active multi-selection drag so every selected drawing follows
    /// the primary drawing's snap state immediately (including on Ctrl release without a move).
    pub(crate) fn apply_modifiers(&mut self, modifiers: Modifiers) {
        self.modifiers = modifiers;
        let held = modifiers.ctrl;
        let mut changed = false;
        for pane in &mut self.data.panes {
            changed |= pane.chart.set_snap_modifier(held);
        }
        if changed {
            self.reapply_multi_drag();
        }
    }

    /// Re-applies the multi-selection drag translation from the stored press-time snapshots.
    /// Called after the snap modifier changes so other selected drawings follow the primary
    /// drawing's snapped or free translation without waiting for another pointer move.
    fn reapply_multi_drag(&mut self) {
        let Some(drag) = &self.drawing_drag else {
            return;
        };
        if !drag.multi {
            return;
        }
        let index = drag.pane;
        let dragged = drag.dragged;
        let before = drag.before.clone();
        let others: Vec<DrawingId> = self
            .data
            .selected_drawings
            .iter()
            .copied()
            .filter(|id| *id != dragged)
            .collect();
        if let Some(pane) = self.data.panes.get_mut(index) {
            drawings_ui::apply_multi_drag(&mut pane.chart, dragged, &others, &before);
        }
    }

    pub(crate) fn pane_at_point(
        &self,
        x: f32,
        y: f32,
        dpi: f32,
        include_header: bool,
    ) -> Option<usize> {
        let header_h = if include_header {
            crate::state::PANE_HEADER_HEIGHT * dpi
        } else {
            0.0
        };
        for index in 0..self.data.visible_panes() {
            let Some(pane) = self.data.panes.get(index) else {
                continue;
            };
            let rect = pane.chart_rect;
            if rect.w <= 1.0 || rect.h <= 1.0 {
                continue;
            }
            let top = rect.y - header_h;
            if x >= rect.x && x <= rect.right() && y >= top && y <= rect.bottom() {
                return Some(index);
            }
        }
        None
    }

    pub(crate) fn handle_chart_input(
        &mut self,
        events: &[InputEvent],
        out: &UiOutput,
        dpi: f32,
        symbol_search_was_open: bool,
        timeframe_menu_was_open: bool,
    ) {
        // Symbol search was open when this frame started (sampled before handle_actions, so
        // both toolkit-initiated closes - X/scrim/Esc on a dropdown or list via ModalClosed -
        // and closes from our own raw handler below keep the chart away from the closing
        // events).
        self.handle_timeframe_menu_input(events, out, dpi, timeframe_menu_was_open);
        self.handle_symbol_search_input(events, out, dpi);
        let overlay_open = out.active_modal.is_some()
            || out.palette_open
            || out.popup_open
            || has_popup_semantics(out)
            || timeframe_menu_was_open
            || symbol_search_was_open;
        let dpi_scale = dpi.max(0.5);
        let toolbar_layout = crate::drawing_toolbar::toolbar_layout(&self.data);
        // A chart context-menu item click, click-away close or Escape close was handled by the
        // toolkit popup layer this frame; the same pointer/key events must not reach the chart.
        let context_menu_consumed = out.actions.iter().any(flyout_consumed);
        for event in events {
            match event {
                InputEvent::KeyDown { key, modifiers, .. } => {
                    self.apply_modifiers(*modifiers);
                    if context_menu_consumed {
                        continue;
                    }
                    if self.replay.is_active()
                        && !overlay_open
                        && !focus_uses_key(out, *key)
                        && !drawing_tool_busy(&self.data.panes[self.data.active_index()])
                    {
                        match key {
                            Key::Space => {
                                self.replay_toggle();
                                continue;
                            }
                            Key::Right => {
                                self.replay_step_forward();
                                continue;
                            }
                            Key::Left => {
                                self.replay_step_back();
                                continue;
                            }
                            Key::Up => {
                                let next = self.replay.speed().next();
                                self.replay_set_speed(next);
                                continue;
                            }
                            Key::Down => {
                                let previous = self.replay.speed().previous();
                                self.replay_set_speed(previous);
                                continue;
                            }
                            _ => {}
                        }
                    }
                    if !overlay_open
                        && !focus_uses_key(out, *key)
                        && self.handle_chart_navigation_key(*key, *modifiers)
                    {
                        continue;
                    }
                    if *key == Key::Enter
                        && !overlay_open
                        && !modifiers.ctrl
                        && !modifiers.shift
                        && !modifiers.alt
                        && !focus_uses_key(out, *key)
                    {
                        // Enter finishes a pending Path (or Brush) preview when the chart owns
                        // the key; focused buttons route Enter to their own action instead.
                        let pane = self.data.active_index();
                        if self.data.panes[pane].chart.has_pending() {
                            let before = self.capture_edit();
                            if let Some(ChartEvent::DrawingCreated(id)) =
                                self.data.panes[pane].chart.finish_pending()
                            {
                                if !self.data.settings.keep_drawing {
                                    self.data.panes[pane]
                                        .chart
                                        .set_drawing_tool(DrawingTool::Select);
                                }
                                self.data.selected_drawings = vec![id];
                                self.drawing_drag = None;
                                self.pending_ctrl_click = None;
                                self.record_edit("Create drawing", before);
                            }
                            continue;
                        }
                    }
                    if *key == Key::Escape && !overlay_open {
                        self.drawing_drag = None;
                        self.pending_ctrl_click = None;
                        self.drawing_toolbar_drag = None;
                        self.interaction_pane = None;
                        self.data.temporary_measure = None;
                        self.data.temporary_measure_start = None;
                        self.data.zoom_rect_armed = false;
                        self.data.zoom_rect_press = None;
                        self.data.zoom_rect_current = None;
                        let pane = self.data.active_index();
                        let chart = &mut self.data.panes[pane].chart;
                        chart.cancel_pending();
                        if chart.drawing_tool != DrawingTool::Select {
                            chart.set_drawing_tool(DrawingTool::Select);
                        } else {
                            chart.cancel_interaction();
                        }
                    }
                }
                InputEvent::KeyUp { modifiers, .. } => {
                    self.apply_modifiers(*modifiers);
                }
                InputEvent::ModifiersChanged(modifiers) => {
                    self.apply_modifiers(*modifiers);
                }
                InputEvent::Focused(false) => {
                    // The window lost focus: treated as Ctrl released so snapping ends now and a
                    // missed modifier key-up cannot leave the snap modifier latched.
                    self.apply_modifiers(Modifiers::NONE);
                    self.pending_ctrl_click = None;
                    for pane in &mut self.data.panes {
                        pane.chart.pointer_leave();
                    }
                    self.interaction_pane = None;
                    self.drawing_drag = None;
                    self.drawing_toolbar_drag = None;
                }
                InputEvent::MouseLeave => {
                    // The pointer left the window client area: clear every pane's crosshair so
                    // the header/status/study readouts return to the latest bar. Active drags and
                    // pending previews survive (the window captures the mouse while dragging).
                    for pane in &mut self.data.panes {
                        pane.chart.pointer_leave();
                    }
                }
                InputEvent::MouseDown {
                    button: MouseButton::Right,
                    x,
                    y,
                    modifiers,
                } => {
                    self.apply_modifiers(*modifiers);
                    if out.active_modal.is_some() || out.palette_open {
                        continue;
                    }
                    if let Some(layout) = toolbar_layout
                        && layout.contains(*x / dpi_scale, *y / dpi_scale)
                    {
                        continue;
                    }
                    if !self.handle_price_axis_right_click(*x, *y) {
                        self.handle_chart_right_click(*x, *y, dpi);
                    }
                }
                InputEvent::MouseDown {
                    button: MouseButton::Middle,
                    x,
                    y,
                    modifiers,
                } => {
                    self.apply_modifiers(*modifiers);
                    if overlay_open || context_menu_consumed {
                        continue;
                    }
                    self.delete_drawing_at_point(*x, *y, dpi);
                }
                InputEvent::MouseDown {
                    button: MouseButton::Left,
                    x,
                    y,
                    modifiers,
                } => {
                    self.apply_modifiers(*modifiers);
                    if overlay_open || context_menu_consumed {
                        continue;
                    }
                    if let Some(layout) = toolbar_layout {
                        let (lx, ly) = (*x / dpi_scale, *y / dpi_scale);
                        if layout.contains(lx, ly) {
                            if layout.handle_contains(lx, ly) {
                                // Start from the clamped on-screen position so the first drag
                                // never jumps when the persisted offset is outside the chart.
                                self.drawing_toolbar_drag = Some(DrawingToolbarDrag {
                                    press_logical: (lx, ly),
                                    start_offset: (
                                        layout.x - layout.chart_x,
                                        layout.y - layout.chart_y,
                                    ),
                                });
                            }
                            continue;
                        }
                    }
                    self.drawing_toolbar_drag = None;
                    // Bottom time-axis `- / + / reset` controls (visible after a time-axis drag).
                    let point = Point::new(*x, *y);
                    if let Some(control) = self
                        .data
                        .panes
                        .get(self.data.active_index())
                        .and_then(|pane| pane.chart.time_axis_control_at(point))
                    {
                        self.apply_time_axis_control(control);
                        self.interaction_pane = None;
                        continue;
                    }
                    let Some(index) = self.pane_at_point(*x, *y, dpi, true) else {
                        self.last_chart_click = None;
                        continue;
                    };
                    let is_double_click = self.record_chart_click(*x, *y, index, dpi);
                    if is_double_click
                        && (self.handle_axis_double_click(*x, *y, index)
                            || self.handle_plot_double_click(*x, *y, index, *modifiers))
                    {
                        self.interaction_pane = None;
                        self.last_chart_click = None;
                        continue;
                    }
                    if self.data.active_pane != index {
                        self.data.active_pane = index;
                        self.data.selected_drawings.clear();
                        self.drawing_drag = None;
                        let primary = self.data.panes[index].chart.selection;
                        if let Some(id) = primary {
                            self.data.selected_drawings.push(id);
                        }
                        self.mark_dirty();
                    }
                    if *y < self.data.panes[index].chart_rect.y {
                        // Click in the pane header: activation only.
                        continue;
                    }
                    // Zoom-in rectangular selection utility (P2-20).
                    if self.data.zoom_rect_armed {
                        if let Some(tf) = self.data.panes[index].chart.transform(0)
                            && tf.plot.contains(point.x, point.y)
                        {
                            self.data.zoom_rect_press = Some(point);
                            self.data.zoom_rect_current = Some(point);
                            self.interaction_pane = Some(index);
                        }
                        continue;
                    }
                    // Eraser cursor: drag erases drawings under the stroke; Ctrl+drag partially
                    // erases polylines/paths/brushes (P2-32).
                    if self.data.panes[index].chart.drawing_tool == DrawingTool::Eraser {
                        let before = self.capture_edit();
                        if self.erase_drawing_at_point(index, point, modifiers.ctrl) {
                            self.record_edit("Erase drawing", before);
                        }
                        self.interaction_pane = Some(index);
                        continue;
                    }
                    // Shift+click temporary Measure readout (P2-28), only in Select mode on
                    // empty plot space so drawing selection and resize keep working.
                    if modifiers.shift
                        && self.data.panes[index].chart.drawing_tool == DrawingTool::Select
                        && self.chart_drawing_hit(index, point).is_none()
                        && let Some(anchor) = self.data.panes[index].chart.pixel_to_data(0, point)
                    {
                        self.handle_shift_measure_click(index, point, anchor);
                        self.interaction_pane = None;
                        continue;
                    }
                    if !modifiers.shift
                        && (self.data.temporary_measure.is_some()
                            || self.data.temporary_measure_start.is_some())
                    {
                        self.data.temporary_measure = None;
                        self.data.temporary_measure_start = None;
                    }
                    let mods = engine_modifiers(*modifiers);
                    let selected_snapshot = self.data.selected_drawings.clone();
                    // Ctrl+click on a drawing toggles multi-selection, but only when the press
                    // stays inside the click threshold; Ctrl+drag on a multi-selection clones;
                    // otherwise Ctrl+drag moves/resizes the drawing with OHLC snapping.
                    let ctrl_toggle = if modifiers.ctrl
                        && self.data.panes[index].chart.drawing_tool == DrawingTool::Select
                    {
                        ctrl_toggle_candidate(
                            index,
                            &self.data.panes[index].chart,
                            point,
                            &selected_snapshot,
                        )
                    } else {
                        None
                    };
                    let edit_before = self.capture_edit();
                    let (tool_at_press, before_drawings, drag_start, event) = {
                        let chart = &mut self.data.panes[index].chart;
                        let tool = chart.drawing_tool;
                        let before = chart.snapshot_drawings();
                        let drag = drawing_drag_start(chart, point, &selected_snapshot);
                        let event = chart.pointer_down(point, mods);
                        (tool, before, drag, event)
                    };
                    self.interaction_pane = Some(index);
                    let mut created_id = None;
                    match event {
                        Some(ChartEvent::DrawingCreated(id)) => {
                            if !self.data.settings.keep_drawing {
                                self.data.panes[index]
                                    .chart
                                    .set_drawing_tool(DrawingTool::Select);
                            }
                            self.data.selected_drawings = vec![id];
                            created_id = Some(id);
                            self.record_edit("Create drawing", edit_before);
                        }
                        Some(ChartEvent::DrawingSelected(Some(id))) => {
                            // A Ctrl press on a drawing that is already part of a multi-selection
                            // keeps the whole selection so the drag (or the click toggle on
                            // release) applies to the stored multi-selection snapshot.
                            let keep_multi = ctrl_toggle.as_ref().is_some_and(|pending| {
                                pending.was_selected && pending.multi_before.len() > 1
                            });
                            if !keep_multi {
                                self.data.selected_drawings = vec![id];
                            }
                        }
                        Some(ChartEvent::DrawingSelected(None)) => {
                            self.data.selected_drawings.clear();
                        }
                        _ => {}
                    }
                    if let Some(id) = created_id {
                        self.drawing_drag = None;
                        self.pending_ctrl_click = None;
                        if tool_at_press == DrawingTool::Text {
                            self.data.drawing_text_draft = String::from("Text");
                            self.data.drawing_text_target = Some((index, id));
                            self.data.dialog = Some(Dialog::DrawingText);
                        }
                    } else if let Some((drag_id, is_resize, multi_before)) = drag_start {
                        let selection = self.data.panes[index].chart.selection;
                        if selection == Some(drag_id) {
                            let multi = !is_resize
                                && multi_before.len() > 1
                                && multi_before.contains(&drag_id);
                            self.drawing_drag = Some(DrawingDrag {
                                pane: index,
                                before: before_drawings,
                                dragged: drag_id,
                                multi,
                            });
                        } else {
                            self.drawing_drag = None;
                        }
                        self.pending_ctrl_click = ctrl_toggle;
                    } else {
                        self.drawing_drag = None;
                        self.pending_ctrl_click = ctrl_toggle;
                    }
                }
                InputEvent::MouseMove { x, y } => {
                    if overlay_open || context_menu_consumed {
                        continue;
                    }
                    let point = Point::new(*x, *y);
                    if !self.data.panes[self.data.active_index()]
                        .chart
                        .drawing_tool
                        .is_drawing()
                    {
                        self.data.cursor_mode_pixel = Some(point);
                    }
                    if self.data.zoom_rect_press.is_some() {
                        self.data.zoom_rect_current = Some(point);
                        continue;
                    }
                    if self.interaction_pane == Some(self.data.active_index())
                        && self.data.panes[self.data.active_index()].chart.drawing_tool
                            == DrawingTool::Eraser
                    {
                        let before = self.capture_edit();
                        let _ = self.erase_drawing_at_point(
                            self.data.active_index(),
                            point,
                            self.modifiers.ctrl,
                        );
                        self.record_edit("Erase drawing", before);
                        continue;
                    }
                    // A press that moves past the click threshold is a drag, never the first
                    // half of a double-click (axis drags start on the time/price axes).
                    if let Some((_, px, py, _)) = self.last_chart_click {
                        let threshold = 6.0 * dpi.max(0.5);
                        if (*x - px).powi(2) + (*y - py).powi(2) > threshold * threshold {
                            self.last_chart_click = None;
                        }
                    }
                    if let Some(drag) = self.drawing_toolbar_drag {
                        let (lx, ly) = (*x / dpi_scale, *y / dpi_scale);
                        if let Some(layout) = crate::drawing_toolbar::toolbar_layout(&self.data) {
                            let desired_x =
                                layout.chart_x + drag.start_offset.0 + (lx - drag.press_logical.0);
                            let desired_y =
                                layout.chart_y + drag.start_offset.1 + (ly - drag.press_logical.1);
                            let (clamped_x, clamped_y) =
                                layout.clamp_position(desired_x, desired_y);
                            let new_offset =
                                (clamped_x - layout.chart_x, clamped_y - layout.chart_y);
                            let old = self.data.settings.drawing_toolbar_offset;
                            if (new_offset.0 - old.0).abs() > f32::EPSILON
                                || (new_offset.1 - old.1).abs() > f32::EPSILON
                            {
                                self.data.settings.drawing_toolbar_offset = new_offset;
                                self.mark_dirty();
                            }
                        }
                        continue;
                    }
                    if let Some(pending) = &self.pending_ctrl_click {
                        let dx = *x - pending.press.x;
                        let dy = *y - pending.press.y;
                        let threshold = CTRL_CLICK_DRAG_THRESHOLD_DIP * dpi.max(0.5);
                        if dx * dx + dy * dy <= threshold * threshold {
                            // Still a click: freeze the drawing and the crosshair until the
                            // pointer leaves the click threshold or releases.
                            continue;
                        }
                        let pane = pending.pane;
                        let multi_before = pending.multi_before.clone();
                        // Ctrl held at pointer-down and moved past the click threshold clones the
                        // selected drawing(s) in place and drags the clones (P2-29). Ctrl pressed
                        // mid-drag (no pending Ctrl+click) keeps #124's snapped move behaviour.
                        self.clone_and_drag_selection(
                            pane,
                            &multi_before,
                            point,
                            engine_modifiers(self.modifiers),
                        );
                        continue;
                    }
                    if let Some(index) = self.interaction_pane {
                        let point = Point::new(*x, *y);
                        let mods = engine_modifiers(self.modifiers);
                        if let Some(pane) = self.data.panes.get_mut(index) {
                            let _ = pane.chart.pointer_move(point, mods);
                        }
                        if let Some(drag) = &self.drawing_drag
                            && drag.pane == index
                        {
                            if self.modifiers.shift && !drag.multi {
                                self.apply_shift_axis_lock(index, drag.dragged);
                            } else if drag.multi {
                                let dragged = drag.dragged;
                                let before = drag.before.clone();
                                let others: Vec<DrawingId> = self
                                    .data
                                    .selected_drawings
                                    .iter()
                                    .copied()
                                    .filter(|id| *id != dragged)
                                    .collect();
                                if let Some(pane) = self.data.panes.get_mut(index) {
                                    drawings_ui::apply_multi_drag(
                                        &mut pane.chart,
                                        dragged,
                                        &others,
                                        &before,
                                    );
                                }
                            }
                        }
                    } else if let Some(index) = self.pane_at_point(*x, *y, dpi, false) {
                        let point = Point::new(*x, *y);
                        let mods = engine_modifiers(self.modifiers);
                        for (other, pane) in self.data.panes.iter_mut().enumerate() {
                            if other == index {
                                pane.chart.pointer_move(point, mods);
                            } else {
                                pane.chart.pointer_leave();
                            }
                        }
                    } else {
                        for pane in &mut self.data.panes {
                            pane.chart.pointer_leave();
                        }
                    }
                }
                InputEvent::MouseUp {
                    button: MouseButton::Left,
                    x,
                    y,
                    modifiers,
                } => {
                    self.apply_modifiers(*modifiers);
                    if context_menu_consumed {
                        continue;
                    }
                    if let Some(press) = self.data.zoom_rect_press.take() {
                        let current = self.data.zoom_rect_current.take().unwrap_or(press);
                        self.data.zoom_rect_armed = false;
                        self.apply_zoom_rect(press, current);
                        self.interaction_pane = None;
                        continue;
                    }
                    if self.interaction_pane == Some(self.data.active_index())
                        && self.data.panes[self.data.active_index()].chart.drawing_tool
                            == DrawingTool::Eraser
                    {
                        self.interaction_pane = None;
                        continue;
                    }
                    // Only a mouse-up that belongs to the toolbar itself is consumed; a chart
                    // interaction (move/resize/pan/Ctrl-drag) started outside the toolbar always
                    // receives pointer_up even when the button is released over the toolbar.
                    if self.interaction_pane.is_none() {
                        if self.drawing_toolbar_drag.take().is_some() {
                            continue;
                        }
                        if let Some(layout) = toolbar_layout
                            && layout.contains(*x / dpi_scale, *y / dpi_scale)
                        {
                            continue;
                        }
                    }
                    if let Some(index) = self.interaction_pane.take() {
                        let point = Point::new(*x, *y);
                        let mods = engine_modifiers(*modifiers);
                        let pending_click = self
                            .pending_ctrl_click
                            .take()
                            .filter(|pending| pending.pane == index);
                        if let Some(pending) = pending_click {
                            // Ctrl+click release without dragging: end the inert drag and toggle
                            // the drawing in the multi-selection relative to the press snapshot.
                            if let Some(pane) = self.data.panes.get_mut(index) {
                                pane.chart.pointer_up(point, mods);
                            }
                            self.drawing_drag = None;
                            let mut next = pending.multi_before;
                            if pending.was_selected {
                                if let Some(position) =
                                    next.iter().position(|selected| *selected == pending.id)
                                {
                                    next.remove(position);
                                }
                            } else if !next.contains(&pending.id) {
                                next.push(pending.id);
                            }
                            self.data.selected_drawings = next;
                            let next_primary = self.data.selected_drawings.last().copied();
                            let _ = self.data.panes[index].chart.select_drawing(next_primary);
                            self.prune_selection();
                            continue;
                        }
                        let before_up = self.capture_edit();
                        let up_event = self
                            .data
                            .panes
                            .get_mut(index)
                            .and_then(|pane| pane.chart.pointer_up(point, mods));
                        if let Some(ChartEvent::DrawingCreated(id)) = up_event {
                            if !self.data.settings.keep_drawing
                                && let Some(pane) = self.data.panes.get_mut(index)
                            {
                                pane.chart.set_drawing_tool(DrawingTool::Select);
                            }
                            self.data.selected_drawings = vec![id];
                            self.drawing_drag = None;
                            self.record_edit("Create drawing", before_up);
                            self.prune_selection();
                            continue;
                        }
                        if let Some(drag) = self.drawing_drag.take()
                            && drag.pane == index
                        {
                            let after = self.data.panes[index].chart.snapshot_drawings();
                            if after != drag.before {
                                let mut before = self.capture_edit();
                                if let Some(slot) = before.drawings.get_mut(index) {
                                    *slot = drag.before.clone();
                                }
                                self.record_edit("Edit drawing", before);
                            }
                        }
                        self.prune_selection();
                    }
                }
                InputEvent::Wheel {
                    x,
                    y,
                    delta_y,
                    modifiers,
                    ..
                } => {
                    self.apply_modifiers(*modifiers);
                    if overlay_open || context_menu_consumed {
                        continue;
                    }
                    if let Some(layout) = toolbar_layout
                        && layout.contains(*x / dpi_scale, *y / dpi_scale)
                    {
                        continue;
                    }
                    if let Some(index) = self.pane_at_point(*x, *y, dpi, false)
                        && let Some(pane) = self.data.panes.get_mut(index)
                    {
                        let _ = pane.chart.wheel(
                            Point::new(*x, *y),
                            *delta_y,
                            engine_modifiers(*modifiers),
                        );
                    }
                }
                _ => {}
            }
        }
    }
}

impl App {
    /// Right-click on a chart pane: hit-test visible unlocked drawings front-to-back, select the
    /// hit drawing (clearing the selection on empty canvas), and open the chart context menu at
    /// the pointer's logical position. Does nothing when the pane has no drawings.
    fn handle_chart_right_click(&mut self, x: f32, y: f32, dpi: f32) {
        let Some(index) = self.pane_at_point(x, y, dpi, false) else {
            self.dismiss_chart_context_menu();
            return;
        };
        let point = Point::new(x, y);
        let target = {
            let chart = &self.data.panes[index].chart;
            chart.transform(0).and_then(|tf| {
                chart.drawings.iter().rev().find_map(|drawing| {
                    hit_test(drawing, &tf, point, DEFAULT_HIT_TOLERANCE).map(|_| drawing.id)
                })
            })
        };
        if target.is_none() && self.data.panes[index].chart.drawings.is_empty() {
            self.dismiss_chart_context_menu();
            return;
        }
        self.interaction_pane = None;
        self.drawing_drag = None;
        self.pending_ctrl_click = None;
        if self.data.active_index() != index {
            self.set_active_pane(index);
        }
        let pane = self.data.active_index();
        self.data.selected_drawings.clear();
        let _ = self.data.panes[pane].chart.select_drawing(None);
        if let Some(id) = target {
            self.data.selected_drawings.push(id);
            let _ = self.data.panes[pane].chart.select_drawing(Some(id));
        }
        self.data.context_menu = Some(DrawingContextMenu { pane, target });
        self.ui.clear_focus();
        let scale = dpi.max(0.5);
        self.ui
            .open_context_menu(ids::chart_context_menu(), x / scale, y / scale);
    }

    /// Keyboard chart navigation (P1-11), respecting replay shortcuts, focused widgets and
    /// selected drawings (arrow keys are reserved for drawing nudge in P2-30).
    ///
    /// Returns `true` when the key was consumed.
    fn handle_chart_navigation_key(&mut self, key: Key, modifiers: Modifiers) -> bool {
        if self.replay.is_active() {
            return false;
        }
        let index = self.data.active_index();
        let selection_blocks_arrows = !self.data.selected_drawings.is_empty();
        if selection_blocks_arrows && !modifiers.ctrl && !modifiers.alt {
            match key {
                Key::Left | Key::Right => {
                    self.nudge_selected_drawings(if key == Key::Right { 1 } else { -1 }, 0);
                    return true;
                }
                Key::Up | Key::Down => {
                    self.nudge_selected_drawings(0, if key == Key::Up { 1 } else { -1 });
                    return true;
                }
                _ => {}
            }
        }
        let Some(chart) = self.data.panes.get_mut(index).map(|pane| &mut pane.chart) else {
            return false;
        };
        match key {
            Key::Left | Key::Right => {
                if selection_blocks_arrows {
                    return false;
                }
                let forward = key == Key::Right;
                // Alt+Shift+Right jumps to the last bar; Alt+Shift+Left to the first.
                if modifiers.alt && modifiers.shift {
                    if forward {
                        chart.jump_to_last();
                    } else {
                        chart.jump_to_first();
                    }
                } else {
                    let delta = if modifiers.ctrl {
                        if forward { 10.0 } else { -10.0 }
                    } else if forward {
                        1.0
                    } else {
                        -1.0
                    };
                    chart.pan_by_bars(delta);
                }
                true
            }
            Key::Home | Key::End => {
                // P2-30 reserves arrow keys for drawing nudge, not Home/End.
                if key == Key::Home {
                    chart.jump_to_first();
                } else {
                    chart.jump_to_last();
                }
                true
            }
            Key::Up | Key::Down if modifiers.ctrl && !modifiers.alt && !modifiers.shift => {
                if key == Key::Up {
                    chart.zoom_in();
                } else {
                    chart.zoom_out();
                }
                true
            }
            // TradingView: plain letter keys open symbol search; auto-scale uses the `A`
            // badge, price-axis double-click or the Auto menu entry (P1-09).
            Key::Enter if modifiers.alt && !modifiers.ctrl && !modifiers.shift => {
                self.toggle_pane_maximize();
                true
            }
            Key::Char('r') if modifiers.alt && !modifiers.ctrl && !modifiers.shift => {
                self.execute_command(crate::commands::CMD_RESET_VIEW, self.data.now_ms);
                true
            }
            Key::Char('l') if modifiers.alt && !modifiers.ctrl && !modifiers.shift => {
                chart.toggle_log_scale(0);
                true
            }
            Key::Char('i') if modifiers.alt && !modifiers.ctrl && !modifiers.shift => {
                chart.toggle_invert_scale(0);
                true
            }
            Key::Char('p') if modifiers.alt && !modifiers.ctrl && !modifiers.shift => {
                chart.set_price_scale_mode(0, ochart_engine::PriceScaleMode::Percent);
                true
            }
            _ => false,
        }
    }

    /// Records a left-button chart click and returns `true` when it forms a double-click on the
    /// same pane within 400 ms and 6 logical pixels.
    fn record_chart_click(&mut self, x: f32, y: f32, pane: usize, dpi: f32) -> bool {
        let now = self.data.now_ms;
        let threshold = 6.0 * dpi.max(0.5);
        let double = self
            .last_chart_click
            .is_some_and(|(time, px, py, last_pane)| {
                last_pane == pane
                    && now.saturating_sub(time) <= 400
                    && ((x - px).powi(2) + (y - py).powi(2)) <= threshold * threshold
            });
        self.last_chart_click = if double {
            None
        } else {
            Some((now, x, y, pane))
        };
        double
    }

    /// Double-click on the time axis fits the time scale; double-click on a pane's price axis
    /// re-enables auto-scale. Plot double-click is left to drawing tools.
    fn handle_axis_double_click(&mut self, x: f32, y: f32, pane: usize) -> bool {
        let point = Point::new(x, y);
        let Some(chart) = self.data.panes.get_mut(pane).map(|p| &mut p.chart) else {
            return false;
        };
        let layout = chart.layout();
        if layout.time_axis.contains(x, y) && chart.time_axis_control_at(point).is_none() {
            chart.fit_time_all();
            chart.time_axis_controls = false;
            return true;
        }
        if let Some(price_pane) = layout
            .plots
            .iter()
            .position(|plot| plot.price_axis.contains(x, y) && !plot.main_plot.is_empty())
        {
            let Some(chart) = self.data.panes.get_mut(price_pane).map(|p| &mut p.chart) else {
                return false;
            };
            chart.panes[0].price_scale.enable_auto();
            chart.refresh_scales();
            chart.time_axis_controls = false;
            return true;
        }
        false
    }

    /// Double-click inside a plot maximizes that pane (sole visible pane); a second double-click
    /// restores the previous layout. Double-click on a drawing is left to drawing tools.
    fn handle_plot_double_click(
        &mut self,
        x: f32,
        y: f32,
        pane: usize,
        modifiers: Modifiers,
    ) -> bool {
        if modifiers.shift || modifiers.alt {
            return false;
        }
        let point = Point::new(x, y);
        let Some(chart) = self.data.panes.get(pane).map(|p| &p.chart) else {
            return false;
        };
        if (self.data.maximized_pane.is_none() && self.data.visible_panes() <= 1)
            || chart.drawing_tool != DrawingTool::Select
            || !chart.layout().in_plot_region(0, point)
            || self.chart_drawing_hit(pane, point).is_some()
        {
            return false;
        }
        self.toggle_pane_maximize();
        true
    }

    /// Toggles pane maximization for `Alt+Enter` and plot double-click (P1-08).
    pub(crate) fn toggle_pane_maximize(&mut self) {
        if let Some(maximized) = self.data.maximized_pane.take() {
            let source = maximized
                .source_index
                .min(self.data.panes.len().saturating_sub(1));
            self.data.panes.swap(0, source);
            self.data.layout_mode = maximized.layout_mode;
            self.data.active_pane = source.min(self.data.visible_panes().saturating_sub(1));
            self.relabel_inactive_drawings_layout();
            self.sync_visible_loads();
            self.mark_dirty();
            return;
        }
        if self.data.visible_panes() <= 1 {
            return;
        }
        let index = self.data.active_index();
        let before = self.capture_edit();
        self.data.maximized_pane = Some(crate::state::MaximizedPane {
            layout_mode: self.data.layout_mode,
            source_index: index,
        });
        if index != 0 {
            self.data.panes.swap(0, index);
        }
        self.data.layout_mode = LayoutMode::Single;
        self.data.active_pane = 0;
        self.relabel_inactive_drawings_layout();
        self.sync_visible_loads();
        self.record_edit("Maximize pane", before);
    }

    /// Applies one of the time-axis `- / + / reset / < / >` controls.
    fn apply_time_axis_control(&mut self, control: ochart_engine::TimeAxisControl) {
        let active = self.data.active_index();
        let Some(chart) = self.data.panes.get_mut(active).map(|pane| &mut pane.chart) else {
            return;
        };
        match control {
            ochart_engine::TimeAxisControl::ZoomOut => {
                chart.zoom_out();
            }
            ochart_engine::TimeAxisControl::ZoomIn => {
                chart.zoom_in();
            }
            ochart_engine::TimeAxisControl::Reset => {
                chart.fit_time_all();
            }
            ochart_engine::TimeAxisControl::ScrollLeft => {
                chart.pan_by_bars(-10.0);
            }
            ochart_engine::TimeAxisControl::ScrollRight => {
                chart.pan_by_bars(10.0);
            }
        }
        // Scroll arrows remain available for repeated clicks; zoom/reset hide the cluster.
        if !matches!(
            control,
            ochart_engine::TimeAxisControl::ScrollLeft
                | ochart_engine::TimeAxisControl::ScrollRight
        ) {
            chart.time_axis_controls = false;
        }
        self.last_chart_click = None;
    }

    /// Right-click on a pane's price axis: open the price-scale context menu for that pane.
    fn handle_price_axis_right_click(&mut self, x: f32, y: f32) -> bool {
        let price_pane = self
            .data
            .panes
            .iter()
            .enumerate()
            .find_map(|(index, pane)| {
                pane.chart
                    .layout()
                    .plots
                    .first()
                    .filter(|plot| plot.price_axis.contains(x, y) && !plot.main_plot.is_empty())
                    .map(|_| index)
            });
        let Some(pane) = price_pane else {
            return false;
        };
        self.dismiss_chart_context_menu();
        self.interaction_pane = None;
        self.drawing_drag = None;
        self.pending_ctrl_click = None;
        if self.data.active_index() != pane {
            self.set_active_pane(pane);
        }
        self.data.price_scale_menu = Some(crate::state::PriceScaleContextMenu { pane });
        self.ui.clear_focus();
        let scale = self.viewport_dpi();
        self.ui
            .open_context_menu(ids::price_scale_context_menu(), x / scale, y / scale);
        true
    }

    fn dismiss_chart_context_menu(&mut self) {
        if self.data.context_menu.take().is_some() || self.data.price_scale_menu.take().is_some() {
            self.ui.close_popup();
        }
    }
}

impl App {
    /// True when a toolkit action belongs to a P2 flyout or chart-management utility and the
    /// raw pointer/key event in the same frame must not reach the chart.
    fn chart_drawing_hit(&self, pane: usize, point: Point) -> Option<DrawingId> {
        let chart = &self.data.panes[pane].chart;
        let tf = chart.transform(0)?;
        chart.drawings.iter().rev().find_map(|drawing| {
            if drawing.locked || !drawing.visible {
                return None;
            }
            hit_test(drawing, &tf, point, DEFAULT_HIT_TOLERANCE).map(|_| drawing.id)
        })
    }

    /// Handles one click of the two-point Shift+click temporary Measure flow (P2-28).
    fn handle_shift_measure_click(&mut self, pane: usize, point: Point, anchor: DataAnchor) {
        let Some(start) = self.data.temporary_measure_start.take() else {
            self.data.temporary_measure = None;
            self.data.temporary_measure_start = Some(anchor);
            self.data.selected_drawings.clear();
            let _ = self.data.panes[pane].chart.select_drawing(None);
            return;
        };
        let chart = &self.data.panes[pane].chart;
        let bars = chart.transform(0).map_or_else(
            || {
                let step = drawings_ui::pane_bar_step_ms(&self.data.panes[pane]).max(1);
                (anchor.time - start.time) / step
            },
            |tf| (tf.time_to_index(anchor.time) - tf.time_to_index(start.time)).round() as i64,
        );
        let percent = if start.price.abs() > 1e-12 {
            (anchor.price - start.price) * 100.0 / start.price
        } else {
            0.0
        };
        self.data.temporary_measure = Some(TemporaryMeasure {
            price_delta: anchor.price - start.price,
            percent,
            bars,
            duration_ms: anchor.time.saturating_sub(start.time),
            start,
            end: anchor,
            anchor_pixel: point,
        });
    }

    /// Deletes an unlocked drawing under `point` (middle-wheel click, P2-30).
    fn delete_drawing_at_point(&mut self, x: f32, y: f32, dpi: f32) {
        let Some(pane) = self.pane_at_point(x, y, dpi, false) else {
            return;
        };
        let Some(id) = self.chart_drawing_hit(pane, Point::new(x, y)) else {
            return;
        };
        let before = self.capture_edit();
        if self.data.panes[pane].chart.delete_drawing(id).is_some() {
            self.data
                .selected_drawings
                .retain(|candidate| *candidate != id);
            self.data
                .object_tree_selected
                .retain(|candidate| *candidate != id);
            self.record_edit("Delete drawing", before);
        }
    }

    /// Erases an unlocked drawing under `point`. With `partial`, variable-anchor tools have the
    /// touched anchors cut or removed (P2-32).
    fn erase_drawing_at_point(&mut self, pane: usize, point: Point, partial: bool) -> bool {
        let Some(hit_id) = self.chart_drawing_hit(pane, point) else {
            return false;
        };
        let chart = &mut self.data.panes[pane].chart;
        let Some(drawing) = chart.drawing(hit_id).cloned() else {
            return false;
        };
        if !partial || !drawing.tool.has_variable_anchors() {
            return chart.delete_drawing(hit_id).is_some();
        }
        let Some(tf) = chart.transform(0) else {
            return false;
        };
        let radius = DEFAULT_HIT_TOLERANCE;
        let touched: Vec<usize> = drawing
            .anchors
            .iter()
            .enumerate()
            .filter(|(_, anchor)| {
                let px = tf.anchor_to_point(anchor);
                ((px.x - point.x).powi(2) + (px.y - point.y).powi(2)).sqrt() <= radius
            })
            .map(|(index, _)| index)
            .collect();
        if touched.is_empty() {
            let mut best: Option<(usize, f32)> = None;
            for (index, anchor) in drawing.anchors.iter().enumerate() {
                let px = tf.anchor_to_point(anchor);
                let distance = ((px.x - point.x).powi(2) + (px.y - point.y).powi(2)).sqrt();
                if best.is_none_or(|(_, previous)| distance < previous) {
                    best = Some((index, distance));
                }
            }
            if let Some((index, _)) = best {
                return self.partial_erase_anchors(pane, hit_id, &[index]);
            }
            return false;
        }
        self.partial_erase_anchors(pane, hit_id, &touched)
    }

    /// Replaces a variable-anchor drawing with its remaining segments/anchors after a partial
    /// erase. Splits into two drawings when both sides have at least two anchors.
    fn partial_erase_anchors(&mut self, pane: usize, id: DrawingId, touched: &[usize]) -> bool {
        let chart = &mut self.data.panes[pane].chart;
        let Some(drawing) = chart.drawing(id).cloned() else {
            return false;
        };
        let mut segments: Vec<Vec<DataAnchor>> = Vec::new();
        let mut current: Vec<DataAnchor> = Vec::new();
        for (index, anchor) in drawing.anchors.iter().enumerate() {
            if touched.contains(&index) {
                if current.len() >= 2 {
                    segments.push(std::mem::take(&mut current));
                } else {
                    current.clear();
                }
            } else {
                current.push(*anchor);
            }
        }
        if current.len() >= 2 {
            segments.push(current);
        }
        if segments.is_empty() {
            // Too few anchors remain to form a valid piece: shorten the original instead.
            let remaining: Vec<DataAnchor> = drawing
                .anchors
                .iter()
                .enumerate()
                .filter(|(index, _)| !touched.contains(index))
                .map(|(_, anchor)| *anchor)
                .collect();
            if drawing.tool.valid_anchor_count(remaining.len()) {
                return chart.set_drawing_anchors(id, remaining);
            }
            return false;
        }
        let style = drawing.style.clone();
        let params = drawing.params.clone();
        let text = drawing.text.clone();
        if chart.delete_drawing(id).is_none() {
            return false;
        }
        for anchors in segments {
            let mut piece = drawing.clone();
            piece.anchors = anchors;
            piece.style = style.clone();
            piece.params = params.clone();
            piece.text = text.clone();
            let _ = chart.add_drawing(piece);
        }
        true
    }

    /// Constrains an active body drag to one axis when Shift is held (P2-27).
    fn apply_shift_axis_lock(&mut self, pane: usize, id: DrawingId) {
        let Some(drag) = &self.drawing_drag else {
            return;
        };
        let Some(original) = drag.before.iter().find(|d| d.id == id).cloned() else {
            return;
        };
        let Some(chart) = self.data.panes.get_mut(pane).map(|p| &mut p.chart) else {
            return;
        };
        let Some(current) = chart.drawing(id).cloned() else {
            return;
        };
        let Some(tf) = chart.transform(0) else {
            return;
        };
        if original.anchors.is_empty() || current.anchors.len() != original.anchors.len() {
            return;
        }
        let first_before = tf.anchor_to_point(&original.anchors[0]);
        let first_now = tf.anchor_to_point(&current.anchors[0]);
        let dx = first_now.x - first_before.x;
        let dy = first_now.y - first_before.y;
        let (time_delta, price_delta) = if dx.abs() >= dy.abs() {
            (current.anchors[0].time - original.anchors[0].time, 0.0)
        } else {
            (0, current.anchors[0].price - original.anchors[0].price)
        };
        let anchors: Vec<DataAnchor> = original
            .anchors
            .iter()
            .map(|anchor| {
                DataAnchor::new(
                    anchor.time.saturating_add(time_delta),
                    drawings_ui::stable_price(anchor.price + price_delta),
                )
            })
            .collect();
        let _ = chart.set_drawing_anchors(id, anchors);
    }

    /// Clones the multi-selection in place, starts dragging the clones and records the clone as
    /// an undoable edit (P2-29).
    fn clone_and_drag_selection(
        &mut self,
        pane: usize,
        selected: &[DrawingId],
        point: Point,
        mods: InputModifiers,
    ) {
        let before = self.capture_edit();
        let chart = &mut self.data.panes[pane].chart;
        chart.cancel_interaction();
        let sources = drawings_ui::copy_drawings(chart, selected);
        let mut created = Vec::new();
        for mut copy in sources {
            if let Some(id) = chart.add_drawing(copy.clone()) {
                copy.id = id;
                created.push(id);
            }
        }
        if created.is_empty() {
            self.pending_ctrl_click = None;
            return;
        }
        let _ = chart.pointer_down(point, mods);
        let after = chart.snapshot_drawings();
        self.data.selected_drawings = created.clone();
        self.data.object_tree_selected = created.clone();
        self.drawing_drag = Some(DrawingDrag {
            pane,
            before: after,
            dragged: created[0],
            multi: false,
        });
        self.pending_ctrl_click = None;
        self.interaction_pane = Some(pane);
        self.record_edit("Clone drawings", before);
    }

    /// Zooms the active pane's time and price scales to the dragged rectangle (P2-20).
    fn apply_zoom_rect(&mut self, a: Point, b: Point) {
        let pane = self.data.active_index();
        let Some(chart) = self.data.panes.get_mut(pane).map(|p| &mut p.chart) else {
            return;
        };
        let Some(tf) = chart.transform(0) else {
            return;
        };
        let plot = tf.plot;
        let (left, right) = if a.x <= b.x { (a.x, b.x) } else { (b.x, a.x) };
        let (top, bottom) = if a.y <= b.y { (a.y, b.y) } else { (b.y, a.y) };
        if right - left < 8.0 || bottom - top < 8.0 {
            return;
        }
        let clipped_left = left.max(plot.x);
        let clipped_right = right.min(plot.right());
        let clipped_top = top.max(plot.y);
        let clipped_bottom = bottom.min(plot.bottom());
        let Some(scale) = chart.panes.first_mut() else {
            return;
        };
        // Time scale: fit the bar span under the dragged rectangle across the full plot width.
        let visible_before = scale.time_scale.visible_bars(plot.w);
        let bars_in_rect = ((clipped_right - clipped_left) / plot.w * visible_before).max(1.0);
        let desired_bar_width = (plot.w / bars_in_rect).clamp(
            ochart_engine::TimeScale::MIN_BAR_WIDTH,
            ochart_engine::TimeScale::MAX_BAR_WIDTH,
        );
        // Anchor the right edge of the dragged rectangle to the right edge of the plot.
        let total_bars = scale.series.len();
        let index_right = scale
            .time_scale
            .x_to_index(clipped_right, plot.x, plot.w, total_bars);
        scale.time_scale.bar_width = desired_bar_width;
        let desired_offset = -((total_bars as f32 - 1.0 - index_right) + 0.5);
        let _ = scale
            .time_scale
            .set_right_offset(desired_offset, plot.w, total_bars);
        // Price scale: show the selected price range with a small margin.
        let high = tf.y_to_price(clipped_top);
        let low = tf.y_to_price(clipped_bottom);
        if low.is_finite() && high.is_finite() && high > low {
            let margin = (high - low) * 0.05;
            let _ = scale.price_scale.set_manual(low - margin, high + margin);
        }
        chart.refresh_scales();
        self.mark_dirty();
    }
}

/// True when `action` closes/activates one of the P2 tool flyouts, preventing the raw input
/// event in the same frame from reaching the chart.
fn flyout_consumed(action: &UiAction) -> bool {
    match action {
        UiAction::MenuClosed(owner) => {
            *owner == ids::chart_context_menu()
                || *owner == ids::price_scale_context_menu()
                || *owner == ids::magnets_menu()
                || *owner == ids::lock_menu()
                || *owner == ids::hide_menu()
                || *owner == ids::remove_menu()
                || ochart_engine::ToolCategory::ALL
                    .iter()
                    .any(|category| *owner == ids::category_flyout_menu(*category))
        }
        UiAction::Clicked(widget) => {
            *widget == ids::ctx_delete_drawing()
                || *widget == ids::ctx_remove_all_drawings()
                || *widget == ids::ctx_drawing_properties()
                || *widget == ids::ctx_toggle_lock_drawing()
                || *widget == ids::ctx_hide_drawing()
                || *widget == ids::ctx_price_auto()
                || *widget == ids::ctx_price_lock_bar_ratio()
                || *widget == ids::ctx_price_move_left()
                || *widget == ids::ctx_price_invert()
                || *widget == ids::ctx_price_regular()
                || *widget == ids::ctx_price_percent()
                || *widget == ids::ctx_price_indexed()
                || *widget == ids::ctx_price_log()
                || *widget == ids::ctx_price_labels_lines()
                || *widget == ids::rail_magnets()
                || *widget == ids::rail_lock_flyout()
                || *widget == ids::rail_hide_flyout()
                || *widget == ids::rail_remove_flyout()
                || *widget == ids::magnet_snap_indicators()
                || *widget == ids::remove_locked_checkbox()
                || *widget == ids::magnets_indicators_note()
                || *widget == ids::lock_indicators_note()
                || *widget == ids::orders_note()
                || *widget == ids::sync_drawings_note()
                || *widget == ids::rail_keep_drawing()
                || *widget == ids::rail_object_tree()
                || *widget == ids::rail_zoom_in_rect()
                || *widget == ids::sync_drawings()
                || ochart_engine::ToolCategory::ALL.iter().any(|category| {
                    *widget == ids::category_flyout(*category)
                        || category
                            .tools()
                            .iter()
                            .any(|tool| *widget == ids::category_flyout_tool(*category, *tool))
                })
                || [
                    ochart_engine::MagnetMode::Off,
                    ochart_engine::MagnetMode::Weak,
                    ochart_engine::MagnetMode::Strong,
                ]
                .iter()
                .any(|mode| *widget == ids::magnet_mode(*mode))
                || [
                    ids::lock_drawings(),
                    ids::lock_indicators(),
                    ids::lock_all(),
                    ids::hide_drawings_item(),
                    ids::hide_indicators(),
                    ids::hide_positions_and_orders(),
                    ids::hide_all(),
                    ids::remove_drawings(),
                    ids::remove_indicators(),
                    ids::remove_both(),
                ]
                .contains(widget)
        }
        _ => false,
    }
}
/// Returns the Ctrl+click toggle candidate for a press at `point` in Select mode, or `None`
/// when the press is not on a drawing or is on a handle of the selected drawing (which always
/// starts a snapped resize).
fn ctrl_toggle_candidate(
    pane: usize,
    chart: &Chart,
    point: Point,
    selected_snapshot: &[DrawingId],
) -> Option<CtrlClickPending> {
    let tf = chart.transform(0)?;
    if let Some(selected) = chart.selection
        && let Some(drawing) = chart.drawing(selected)
        && hit_handle(drawing, &tf, point, HANDLE_HIT_TOLERANCE).is_some()
    {
        return None;
    }
    let (id, _hit) = chart.drawings.iter().rev().find_map(|drawing| {
        hit_test(drawing, &tf, point, DEFAULT_HIT_TOLERANCE).map(|hit| (drawing.id, hit))
    })?;
    Some(CtrlClickPending {
        pane,
        id,
        press: point,
        was_selected: selected_snapshot.contains(&id),
        multi_before: selected_snapshot.to_vec(),
    })
}

fn drawing_drag_start(
    chart: &Chart,
    point: Point,
    multi_before: &[DrawingId],
) -> Option<(DrawingId, bool, Vec<DrawingId>)> {
    if chart.drawing_tool != DrawingTool::Select {
        return None;
    }
    let tf = chart.transform(0)?;
    if let Some(selected) = chart.selection
        && let Some(drawing) = chart.drawing(selected)
        && hit_handle(drawing, &tf, point, HANDLE_HIT_TOLERANCE).is_some()
    {
        return Some((selected, true, multi_before.to_vec()));
    }
    chart.drawings.iter().rev().find_map(|drawing| {
        hit_test(drawing, &tf, point, DEFAULT_HIT_TOLERANCE)
            .map(|_| (drawing.id, false, multi_before.to_vec()))
    })
}

/// True when the focused toolkit widget consumes `key` itself (typing, dropdown/tab/list
/// navigation, or Space/Enter activating the focused button/toggle). Replay shortcuts only
/// apply to keys the focused widget leaves unconsumed.
fn focus_uses_key(out: &UiOutput, key: Key) -> bool {
    let Some(focused) = out.focused else {
        return false;
    };
    let Some(root) = out.semantics_root() else {
        return false;
    };
    let Some(node) = root.find(focused) else {
        return false;
    };
    match node.role {
        ochart_ui::Role::TextInput
        | ochart_ui::Role::ComboBox
        | ochart_ui::Role::TabList
        | ochart_ui::Role::Tab
        | ochart_ui::Role::Slider
        | ochart_ui::Role::List
        | ochart_ui::Role::ListItem
        | ochart_ui::Role::Menu
        | ochart_ui::Role::MenuItem => true,
        ochart_ui::Role::Button | ochart_ui::Role::CheckBox | ochart_ui::Role::RadioButton => {
            key == Key::Space || key == Key::Enter
        }
        _ => false,
    }
}

/// True while a non-Select drawing tool is armed on the pane (so replay keys yield to it).
fn drawing_tool_busy(pane: &PaneRuntime) -> bool {
    pane.chart.drawing_tool != DrawingTool::Select
}

pub(crate) fn has_popup_semantics(out: &UiOutput) -> bool {
    let mut found = false;
    if let Some(root) = out.semantics_root() {
        root.visit(&mut |node| {
            if node.role == ochart_ui::Role::Menu
                || (node.role == ochart_ui::Role::List && node.name == "Options")
            {
                found = true;
            }
        });
    }
    found
}
