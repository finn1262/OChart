//! Chart pointer/keyboard routing, drawing interaction (selection, multi-select, drags,
//! pending previews, text tool) and display-list assembly with study legends.

use super::*;
use ochart_engine::{
    ChartEvent, DEFAULT_HIT_TOLERANCE, HANDLE_HIT_TOLERANCE, hit_handle, hit_test,
};
use ochart_platform::MouseButton;
use ochart_render::Point;

impl App {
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

    pub(crate) fn handle_chart_input(&mut self, events: &[InputEvent], out: &UiOutput, dpi: f32) {
        let overlay_open =
            out.active_modal.is_some() || out.palette_open || has_popup_semantics(out);
        for event in events {
            match event {
                InputEvent::KeyDown { key, modifiers, .. } => {
                    self.modifiers = *modifiers;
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
                    if *key == Key::Escape && !overlay_open {
                        self.drawing_drag = None;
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
                    self.modifiers = *modifiers;
                }
                InputEvent::Focused(false) => {
                    for pane in &mut self.data.panes {
                        pane.chart.pointer_leave();
                    }
                    self.interaction_pane = None;
                    self.drawing_drag = None;
                }
                InputEvent::MouseDown {
                    button: MouseButton::Left,
                    x,
                    y,
                    modifiers,
                } => {
                    self.modifiers = *modifiers;
                    if overlay_open {
                        continue;
                    }
                    let Some(index) = self.pane_at_point(*x, *y, dpi, true) else {
                        continue;
                    };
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
                    let point = Point::new(*x, *y);
                    let mods = engine_modifiers(*modifiers);
                    // Ctrl+click on a drawing toggles multi-selection without starting a drag.
                    if self.data.panes[index].chart.drawing_tool == DrawingTool::Select
                        && modifiers.ctrl
                    {
                        let hit_id = {
                            let chart = &self.data.panes[index].chart;
                            chart.transform(0).and_then(|tf| {
                                chart
                                    .drawings
                                    .iter()
                                    .rev()
                                    .find(|drawing| {
                                        hit_test(drawing, &tf, point, DEFAULT_HIT_TOLERANCE)
                                            .is_some()
                                    })
                                    .map(|drawing| drawing.id)
                            })
                        };
                        if let Some(id) = hit_id {
                            if let Some(position) = self
                                .data
                                .selected_drawings
                                .iter()
                                .position(|selected| *selected == id)
                            {
                                self.data.selected_drawings.remove(position);
                            } else {
                                self.data.selected_drawings.push(id);
                            }
                            let next_primary = self.data.selected_drawings.last().copied();
                            let _ = self.data.panes[index].chart.select_drawing(next_primary);
                            continue;
                        }
                        self.data.selected_drawings.clear();
                    }
                    let edit_before = self.capture_edit();
                    let selected_snapshot = self.data.selected_drawings.clone();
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
                            self.data.selected_drawings = vec![id];
                        }
                        Some(ChartEvent::DrawingSelected(None)) => {
                            self.data.selected_drawings.clear();
                        }
                        _ => {}
                    }
                    if let Some(id) = created_id {
                        self.drawing_drag = None;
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
                    } else {
                        self.drawing_drag = None;
                    }
                }
                InputEvent::MouseMove { x, y } => {
                    if overlay_open {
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
                    self.modifiers = *modifiers;
                    if let Some(index) = self.interaction_pane.take() {
                        let point = Point::new(*x, *y);
                        let mods = engine_modifiers(*modifiers);
                        if let Some(pane) = self.data.panes.get_mut(index) {
                            pane.chart.pointer_up(point, mods);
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
                    self.modifiers = *modifiers;
                    if overlay_open {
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

    pub(crate) fn attach_charts(&mut self, out: &mut UiOutput, dpi: f32) {
        let mut marker_rects: [Option<Rect>; MAX_PANES] = [None; MAX_PANES];
        for item in &out.display_list.items {
            if let ochart_render::DisplayItem::Rect {
                rect,
                radius,
                fill: Some(fill),
                border: None,
            } = item
                && *radius == 0.0
                && let Some(index) = ui_shell::marker_index(*fill)
                && index < MAX_PANES
            {
                marker_rects[index] = Some(*rect);
            }
        }
        let mut lists: Vec<Option<ochart_render::DisplayList>> = vec![None; MAX_PANES];
        let active_index = self.data.active_index();
        let theme_kind = self.data.settings.theme.chart_kind();
        let timezone = self.data.settings.timezone.clone();
        let magnet = self.data.settings.magnet;
        let visible = self.data.visible_panes();
        let catalog = &self.data.catalog;
        for index in 0..visible.min(MAX_PANES) {
            let Some(rect) = marker_rects[index] else {
                continue;
            };
            let Some(pane) = self.data.panes.get_mut(index) else {
                continue;
            };
            if pane.chart_rect != rect {
                pane.chart_rect = rect;
            }
            if pane.chart.area != rect {
                pane.chart.set_area(rect);
            }
            let theme = chart_theme(theme_kind, dpi, index == active_index);
            pane.chart.set_theme(theme.clone());
            let _ = pane.chart.set_timezone(&timezone);
            pane.chart.magnet = magnet;
            let mut list = pane.chart.build_display_list();
            let decimals = pane_decimals(pane);
            crate::studies::append_legend_to_list(&mut list, pane, catalog, decimals, &theme);
            crate::alerts_ui::append_alert_lines(
                &mut list,
                &pane.config,
                self.alerts.engine.rules(),
                pane.chart.transform(0).as_ref(),
                &theme,
                decimals,
            );
            lists[index] = Some(list);
        }
        let old_items = std::mem::take(&mut out.display_list.items);
        let mut merged = Vec::with_capacity(old_items.len());
        for item in old_items {
            let mut replaced = false;
            if let ochart_render::DisplayItem::Rect {
                rect,
                radius,
                fill: Some(fill),
                border: None,
            } = &item
                && *radius == 0.0
                && let Some(index) = ui_shell::marker_index(*fill)
                && index < MAX_PANES
                && marker_rects[index] == Some(*rect)
            {
                if let Some(list) = lists[index].as_ref() {
                    merged.extend(list.items.iter().cloned());
                }
                replaced = true;
            }
            if !replaced {
                merged.push(item);
            }
        }
        out.display_list.items = merged;
    }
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

fn pane_decimals(pane: &PaneRuntime) -> u32 {
    let start = pane.bars.len().saturating_sub(120);
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for bar in &pane.bars[start..] {
        low = low.min(bar.low());
        high = high.max(bar.high());
    }
    if low.is_finite() && high.is_finite() {
        ochart_core::format::decimals_for_range(low, high).clamp(2, 4)
    } else {
        2
    }
}

fn has_popup_semantics(out: &UiOutput) -> bool {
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
