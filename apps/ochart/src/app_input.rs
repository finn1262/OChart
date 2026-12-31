//! Chart pointer/keyboard routing, drawing interaction (selection, multi-select, drags,
//! pending previews, text tool) and display-list assembly with study legends.

use super::*;
use crate::state::DrawingContextMenu;
use ochart_engine::{
    ChartEvent, DEFAULT_HIT_TOLERANCE, HANDLE_HIT_TOLERANCE, hit_handle, hit_test,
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
        let context_menu_consumed = out.actions.iter().any(|action| match action {
            UiAction::MenuClosed(owner) => {
                *owner == ids::chart_context_menu() || *owner == ids::price_scale_context_menu()
            }
            UiAction::Clicked(widget) => {
                *widget == ids::ctx_delete_drawing()
                    || *widget == ids::ctx_remove_all_drawings()
                    || *widget == ids::ctx_drawing_properties()
                    || *widget == ids::ctx_toggle_lock_drawing()
                    || *widget == ids::ctx_hide_drawing()
                    || *widget == ids::ctx_price_auto()
                    || *widget == ids::ctx_price_invert()
                    || *widget == ids::ctx_price_regular()
                    || *widget == ids::ctx_price_percent()
                    || *widget == ids::ctx_price_indexed()
                    || *widget == ids::ctx_price_log()
                    || *widget == ids::ctx_price_labels_lines()
            }
            _ => false,
        });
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
                                self.data.panes[pane]
                                    .chart
                                    .set_drawing_tool(DrawingTool::Select);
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
                    if is_double_click && self.handle_axis_double_click(*x, *y, index) {
                        self.interaction_pane = None;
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
                    let mods = engine_modifiers(*modifiers);
                    let selected_snapshot = self.data.selected_drawings.clone();
                    // Ctrl+click on a drawing toggles multi-selection, but only when the press
                    // stays inside the click threshold; Ctrl+drag moves/resizes the drawing with
                    // OHLC snapping. Handles of the selected drawing always start a snapped resize.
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
                            self.data.panes[index]
                                .chart
                                .set_drawing_tool(DrawingTool::Select);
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
                        // The press became a drag: subsequent moves are snapped body drags.
                        self.pending_ctrl_click = None;
                    }
                    if let Some(index) = self.interaction_pane {
                        let point = Point::new(*x, *y);
                        let mods = engine_modifiers(self.modifiers);
                        if let Some(pane) = self.data.panes.get_mut(index) {
                            let _ = pane.chart.pointer_move(point, mods);
                        }
                        if let Some(drag) = &self.drawing_drag
                            && drag.pane == index
                            && drag.multi
                        {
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
                            if let Some(pane) = self.data.panes.get_mut(index) {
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
        let Some(chart) = self.data.panes.get_mut(index).map(|pane| &mut pane.chart) else {
            return false;
        };
        let selection_blocks_arrows = !self.data.selected_drawings.is_empty();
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
            Key::Char('a') if modifiers.is_empty() => {
                chart.toggle_auto_scale(0);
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

    /// Applies one of the time-axis `- / + / reset` controls.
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
        }
        chart.time_axis_controls = false;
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
