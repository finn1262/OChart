//! Input routing pass: pointer, wheel, keyboard, text input, focus, shortcuts, popups, modal
//! focus trapping and the command palette.
//!
//! Routing runs after the build/layout pass on the finished element tree and before painting.
//! It updates persistent [`UiState`] and per-frame transient node flags, and appends
//! [`UiAction`]s for the application.

use ochart_platform::{Clipboard, InputEvent, Key, Modifiers, MouseButton};
use ochart_text::TextRasterizer;

use crate::action::UiAction;
use crate::builder::format_number;
use crate::command::CommandRegistry;
use crate::geom::LRect;
use crate::id::Id;
use crate::state::{Capture, PopupKind, PopupState, TextBuffer, UiState};
use crate::text_util;
use crate::theme::{Theme, TypeToken};
use crate::tree::{
    FrameData, Layer, NodeKind, Orientation, build_popup_info, palette_layout, toast_action_rect,
    translate_nodes,
};

/// Scrollbar geometry: thumb rectangle (for painting/hit-testing) and maximum scroll offset.
pub(crate) fn scrollbar_geometry(
    rect: LRect,
    content_h: f32,
    viewport_h: f32,
    offset: f32,
    theme: &Theme,
) -> Option<(LRect, f32)> {
    if content_h <= viewport_h + 0.5 || viewport_h <= 8.0 || rect.w < 16.0 {
        return None;
    }
    let max_scroll = content_h - viewport_h;
    let lane = theme.sizes.scrollbar;
    let thumb_w = theme.sizes.scrollbar_thumb;
    let track_top = rect.y + 2.0;
    let track_h = (rect.h - 4.0).max(1.0);
    let thumb_h = ((viewport_h / content_h) * track_h)
        .max(theme.sizes.scrollbar_min_thumb.min(track_h))
        .min(track_h);
    let ratio = if max_scroll > 0.0 {
        (offset / max_scroll).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let thumb_top = track_top + ratio * (track_h - thumb_h);
    let thumb = LRect::new(
        rect.right() - lane + (lane - thumb_w) * 0.5,
        thumb_top,
        thumb_w,
        thumb_h,
    );
    Some((thumb, max_scroll))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Top {
    Palette,
    Modal(usize),
    Popup,
    Base,
}

struct Route<'a, 't> {
    frame: &'a mut FrameData,
    state: &'a mut UiState,
    commands: &'a CommandRegistry,
    theme: &'a Theme,
    text: &'t mut dyn TextRasterizer,
    clipboard: &'t mut dyn Clipboard,
    actions: &'a mut Vec<UiAction>,
    dpi: f32,
    now_ms: i64,
}

struct EditResult {
    consumed: bool,
    changed: bool,
    submitted: bool,
    cancelled: bool,
}

impl EditResult {
    fn none() -> Self {
        Self {
            consumed: false,
            changed: false,
            submitted: false,
            cancelled: false,
        }
    }
}

/// Routes `events` through the frame tree and persistent state.
#[allow(clippy::too_many_arguments)]
pub(crate) fn route(
    frame: &mut FrameData,
    state: &mut UiState,
    commands: &CommandRegistry,
    theme: &Theme,
    text: &mut dyn TextRasterizer,
    clipboard: &mut dyn Clipboard,
    events: &[InputEvent],
    actions: &mut Vec<UiAction>,
) {
    let dpi = safe_scale(frame.dpi);
    let now_ms = frame.now_ms;
    let mut router = Route {
        frame,
        state,
        commands,
        theme,
        text,
        clipboard,
        actions,
        dpi,
        now_ms,
    };
    router.begin();
    for event in events {
        router.event(event);
    }
    router.refresh_hover();
    router.end();
}

fn safe_scale(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        1.0
    }
}

fn char_key(key: Key, ch: char) -> bool {
    matches!(key, Key::Char(c) if c.eq_ignore_ascii_case(&ch))
}

fn is_f_key(key: Key) -> bool {
    matches!(
        key,
        Key::F1
            | Key::F2
            | Key::F3
            | Key::F4
            | Key::F5
            | Key::F6
            | Key::F7
            | Key::F8
            | Key::F9
            | Key::F10
            | Key::F11
            | Key::F12
    )
}

fn hit_test_base(frame: &FrameData, x: f32, y: f32) -> Option<usize> {
    (0..frame.nodes.len()).rev().find(|&idx| {
        let node = &frame.nodes[idx];
        node.layer == Layer::Base && node.interactive && !node.disabled && node.hit_contains(x, y)
    })
}

fn is_descendant(frame: &FrameData, mut idx: usize, ancestor: usize) -> bool {
    if idx == ancestor {
        return true;
    }
    while let Some(parent) = frame.nodes[idx].parent {
        if parent == ancestor {
            return true;
        }
        idx = parent;
    }
    false
}

fn hit_test_subtree(frame: &FrameData, root: usize, layer: Layer, x: f32, y: f32) -> Option<usize> {
    (0..frame.nodes.len()).rev().find(|&idx| {
        let node = &frame.nodes[idx];
        (idx == root || is_descendant(frame, idx, root))
            && node.layer == layer
            && node.interactive
            && !node.disabled
            && node.hit_contains(x, y)
    })
}

fn scroll_metrics(frame: &FrameData, idx: usize) -> Option<(f32, f32)> {
    match &frame.nodes[idx].kind {
        NodeKind::ScrollArea(data) => Some((data.content_h, data.viewport_h)),
        NodeKind::VirtualList(data) => Some((data.content_h, data.viewport_h)),
        _ => None,
    }
}

impl Route<'_, '_> {
    // ----- frame lifecycle --------------------------------------------------------------

    fn begin(&mut self) {
        // Modal transitions: initial focus when a modal appears, restore when all are gone.
        let open_modals: Vec<(usize, Id)> = self
            .frame
            .modals
            .iter()
            .filter_map(|&idx| {
                let id = self.frame.nodes[idx].id;
                if self.state.dismissed_modal == Some((self.state.frame, id)) {
                    None
                } else {
                    Some((idx, id))
                }
            })
            .collect();
        let open_ids: Vec<Id> = open_modals.iter().map(|&(_, id)| id).collect();
        if let Some(&(modal_idx, modal_id)) = open_modals.last() {
            if !self.state.last_modals.contains(&modal_id) {
                // A newly opened modal closes any popup that was opened from the layer below it.
                self.close_popup_silent();
                let focus_inside = self.state.focus.is_some_and(|focus| {
                    self.frame
                        .nodes
                        .iter()
                        .position(|node| node.id == focus)
                        .is_some_and(|idx| {
                            idx == modal_idx || is_descendant(self.frame, idx, modal_idx)
                        })
                });
                if !focus_inside {
                    self.state.modal_restore_focus = self.state.focus;
                    let order = self.frame.focus_order(modal_idx, false, Layer::Overlay);
                    if let Some(&first) = order.first() {
                        let first_id = self.frame.nodes[first].id;
                        self.state.focus = Some(first_id);
                        self.focus_widget(first_id);
                    } else {
                        self.state.focus = None;
                    }
                    self.state.focus_visible = true;
                }
                self.state.last_modals = open_ids;
            }
        } else if !self.state.last_modals.is_empty() {
            self.state.last_modals.clear();
            self.restore_focus_after_overlay();
        }
        // Popup validity: drop popups whose owner vanished, conflict with the palette, or
        // belong to a layer underneath the active modal. A popup owned by a control inside the
        // active modal stays open and sits above the dialog.
        if self.state.popup.is_some() {
            let allowed = self.frame.popup.is_some()
                && !self.state.palette_open
                && match self.active_modal() {
                    Some(modal) => self.frame.popup.as_ref().is_some_and(|info| {
                        info.owner == modal || is_descendant(self.frame, info.owner, modal)
                    }),
                    None => true,
                };
            if !allowed {
                self.close_popup_silent();
            }
        }
        // Focus validity.
        if !self.state.palette_open {
            let active_modal = self.active_modal();
            if let Some(focus) = self.state.focus {
                let valid = self
                    .frame
                    .nodes
                    .iter()
                    .enumerate()
                    .position(|(idx, node)| {
                        if node.id != focus || node.disabled || !node.focusable {
                            return false;
                        }
                        match active_modal {
                            Some(modal) => idx == modal || is_descendant(self.frame, idx, modal),
                            None => node.layer == Layer::Base,
                        }
                    })
                    .is_some();
                if !valid {
                    self.state.focus = None;
                }
            }
        }
    }

    fn end(&mut self) {
        // Toast timers: hovered toasts pause their dwell (remaining time is preserved).
        let pointer = if self.state.pointer_inside {
            self.state.pointer
        } else {
            None
        };
        let mut to_dismiss: Vec<Id> = Vec::new();
        for &idx in &self.frame.toasts {
            let (id, kind, has_action, rect) = match &self.frame.nodes[idx].kind {
                NodeKind::Toast { kind, action, .. } => (
                    self.frame.nodes[idx].id,
                    *kind,
                    action.is_some(),
                    self.frame.nodes[idx].rect,
                ),
                _ => continue,
            };
            let visible = !state_dismissed(self.state, id);
            if !visible {
                continue;
            }
            let hovered = pointer.is_some_and(|(x, y)| rect.contains(x, y));
            let node_state = self.state.node(id);
            node_state.toast.hovered = hovered;
            let previous = node_state.toast.last_frame_ms.unwrap_or(self.now_ms);
            let elapsed = (self.now_ms - previous).max(0);
            node_state.toast.last_frame_ms = Some(self.now_ms);
            let shown = *node_state.toast.shown_ms.get_or_insert(self.now_ms);
            if kind.is_error() {
                continue;
            }
            if hovered {
                // Pause: advance the start by the hovered interval so the remaining dwell is
                // preserved when the pointer leaves.
                node_state.toast.shown_ms = Some(shown.saturating_add(elapsed));
                continue;
            }
            let dwell = if has_action {
                self.theme.motion.toast_dwell_action_ms
            } else {
                self.theme.motion.toast_dwell_ms
            };
            if self.now_ms - shown >= dwell && !node_state.toast.dismissed {
                node_state.toast.dismissed = true;
                to_dismiss.push(id);
            }
        }
        for id in to_dismiss {
            self.actions.push(UiAction::ToastDismissed(id));
        }
        // Focus flags on nodes.
        let focus = self.state.focus;
        let visible = self.state.focus_visible;
        for node in &mut self.frame.nodes {
            node.focused = focus == Some(node.id);
            node.focus_visible = node.focused && visible;
        }
        // Tooltip suppression lasts for the frame that pressed/scrolled/dismissed; the next
        // frame restarts the 400 ms dwell even without pointer movement (focus-triggered tips).
        self.state.tooltip_suppressed = false;
    }

    /// True when an open popup belongs to the active layer: either no modal is active, or the
    /// popup owner is a control inside the active modal subtree.
    fn popup_allowed(&self) -> bool {
        let Some(info) = self.frame.popup.as_ref() else {
            return false;
        };
        if self.state.popup.is_none() {
            return false;
        }
        match self.active_modal() {
            Some(modal) => info.owner == modal || is_descendant(self.frame, info.owner, modal),
            None => true,
        }
    }

    fn top_layer(&self) -> Top {
        if self.state.palette_open {
            return Top::Palette;
        }
        if self.popup_allowed() {
            return Top::Popup;
        }
        if let Some(modal) = self.active_modal() {
            return Top::Modal(modal);
        }
        Top::Base
    }

    fn active_modal(&self) -> Option<usize> {
        self.frame.modals.iter().rev().copied().find(|&idx| {
            let id = self.frame.nodes[idx].id;
            self.state.dismissed_modal != Some((self.state.frame, id))
        })
    }

    fn rebuild_popup(&mut self) {
        if let Some(popup) = self.state.popup.clone() {
            self.frame.popup = build_popup_info(self.frame, &popup, self.theme);
        } else {
            self.frame.popup = None;
        }
    }

    fn open_popup(&mut self, owner: Id, kind: PopupKind, highlight: usize) {
        self.state.popup = Some(PopupState {
            owner,
            kind,
            highlight,
        });
        self.rebuild_popup();
    }

    /// Closes any open popup without emitting an action or moving focus (used when a popup
    /// becomes invalid because its owner vanished or another layer took over).
    fn close_popup_silent(&mut self) {
        self.state.popup = None;
        self.frame.popup = None;
    }

    fn close_popup(&mut self, emit_closed: bool) {
        let Some(popup) = self.state.popup.take() else {
            self.frame.popup = None;
            return;
        };
        self.frame.popup = None;
        if emit_closed {
            self.actions.push(UiAction::MenuClosed(popup.owner));
        }
        let owner_focusable = self.frame.nodes.iter().any(|node| {
            node.id == popup.owner
                && matches!(
                    node.kind,
                    NodeKind::Dropdown { .. } | NodeKind::MenuButton { .. }
                )
        });
        if owner_focusable {
            self.state.focus = Some(popup.owner);
            self.state.focus_visible = true;
        }
    }

    fn suppress_tooltips(&mut self) {
        self.state.tooltip_suppressed = true;
        for &idx in &self.frame.tooltips {
            let id = self.frame.nodes[idx].id;
            self.state.node(id).hover_start_ms = None;
        }
    }

    // ----- events -----------------------------------------------------------------------

    fn event(&mut self, event: &InputEvent) {
        match event {
            InputEvent::MouseMove { x, y } => {
                let (lx, ly) = (x / self.dpi, y / self.dpi);
                self.state.pointer = Some((lx, ly));
                self.state.pointer_inside = true;
                if self.state.tooltip_suppressed {
                    self.state.tooltip_suppressed = false;
                    for &idx in &self.frame.tooltips {
                        let id = self.frame.nodes[idx].id;
                        self.state.node(id).hover_start_ms = None;
                    }
                }
                self.pointer_move(lx, ly);
                self.hover_popup_item(lx, ly);
                self.refresh_hover();
            }
            InputEvent::MouseDown {
                button,
                x,
                y,
                modifiers,
            } => {
                let (lx, ly) = (x / self.dpi, y / self.dpi);
                self.state.pointer = Some((lx, ly));
                self.state.pointer_inside = true;
                self.suppress_tooltips();
                self.mouse_down(*button, lx, ly, *modifiers);
                self.refresh_hover();
            }
            InputEvent::MouseUp { button, x, y, .. } => {
                let (lx, ly) = (x / self.dpi, y / self.dpi);
                self.state.pointer = Some((lx, ly));
                self.state.pointer_inside = true;
                self.mouse_up(*button, lx, ly);
                self.refresh_hover();
            }
            InputEvent::Wheel { x, y, delta_y, .. } => {
                let (lx, ly) = (x / self.dpi, y / self.dpi);
                self.state.pointer = Some((lx, ly));
                self.state.pointer_inside = true;
                self.suppress_tooltips();
                self.wheel(lx, ly, *delta_y);
                self.refresh_hover();
            }
            InputEvent::KeyDown {
                key,
                modifiers,
                repeat,
            } => {
                self.key_down(*key, *modifiers, *repeat);
                self.refresh_hover();
            }
            InputEvent::TextInput(text) => {
                self.text_input(text);
                self.refresh_hover();
            }
            InputEvent::Focused(false) | InputEvent::MouseLeave => {
                self.state.pointer_inside = false;
                self.state.hover = None;
                self.state.pressed = None;
                self.state.capture = None;
                self.state.toast_press = None;
                self.refresh_hover();
            }
            InputEvent::Focused(true)
            | InputEvent::KeyUp { .. }
            | InputEvent::ModifiersChanged(_)
            | InputEvent::Resize { .. }
            | InputEvent::CloseRequested
            | InputEvent::DpiChanged { .. } => {}
        }
    }

    // ----- hover & tooltips -------------------------------------------------------------

    /// Updates the open popup's highlight from the pointer position (mouse movement only).
    fn hover_popup_item(&mut self, x: f32, y: f32) {
        if !self.popup_allowed() {
            return;
        }
        let Some(info) = self.frame.popup.clone() else {
            return;
        };
        if let Some(item) = info
            .items
            .iter()
            .find(|item| item.enabled && item.rect.contains(x, y))
        {
            if let Some(popup) = self.state.popup.as_mut() {
                popup.highlight = item.index;
            }
        }
    }

    fn refresh_hover(&mut self) {
        for node in &mut self.frame.nodes {
            node.hovered = false;
        }
        self.state.hover = None;
        let Some((px, py)) = self.state.pointer else {
            self.update_tooltips();
            return;
        };
        if !self.state.pointer_inside {
            self.update_tooltips();
            return;
        }
        match self.top_layer() {
            Top::Base => {
                if self.toast_at(px, py).is_some() {
                    self.update_tooltips();
                    return;
                }
                if let Some(idx) = hit_test_base(self.frame, px, py) {
                    self.state.hover = Some(self.frame.nodes[idx].id);
                    self.frame.nodes[idx].hovered = true;
                    // Mark scroll ancestors hovered (scrollbar visibility) and virtual rows.
                    let mut chain = vec![idx];
                    let mut cursor = idx;
                    while let Some(parent) = self.frame.nodes[cursor].parent {
                        chain.push(parent);
                        cursor = parent;
                    }
                    for &ancestor in &chain {
                        if matches!(
                            self.frame.nodes[ancestor].kind,
                            NodeKind::ScrollArea(_) | NodeKind::VirtualList(_)
                        ) && self.frame.nodes[ancestor].rect.contains(px, py)
                        {
                            self.frame.nodes[ancestor].hovered = true;
                            if let Some(row) = row_node_at(self.frame, ancestor, px, py) {
                                self.frame.nodes[row].hovered = true;
                            }
                        }
                    }
                }
            }
            Top::Modal(modal) => {
                if let Some(idx) = hit_test_subtree(self.frame, modal, Layer::Overlay, px, py) {
                    self.state.hover = Some(self.frame.nodes[idx].id);
                    self.frame.nodes[idx].hovered = true;
                }
            }
            Top::Popup | Top::Palette => {
                // Popup hover highlighting is applied on MouseMove only (hover_popup_item) so
                // keyboard navigation is never overridden by a stationary pointer.
            }
        }
        self.update_tooltips();
    }

    fn update_tooltips(&mut self) {
        let layer = self.top_layer();
        let pointer = if self.state.pointer_inside {
            self.state.pointer
        } else {
            None
        };
        let tooltips = self.frame.tooltips.clone();
        for idx in tooltips {
            let (id, rect) = {
                let node = &self.frame.nodes[idx];
                (node.id, node.rect)
            };
            if !matches!(layer, Top::Base) || self.state.tooltip_suppressed {
                self.state.node(id).hover_start_ms = None;
                continue;
            }
            let pointer_hover = pointer.is_some_and(|(x, y)| rect.contains(x, y));
            let focus_inside = crate::tree::focused_in_subtree(self.frame, self.state.focus, idx);
            let trigger =
                (pointer_hover && self.state.capture.is_none() && self.state.pressed.is_none())
                    || focus_inside;
            let node_state = self.state.node(id);
            if trigger {
                if node_state.hover_start_ms.is_none() {
                    node_state.hover_start_ms = Some(self.now_ms);
                }
            } else {
                node_state.hover_start_ms = None;
            }
        }
    }

    // ----- pointer ----------------------------------------------------------------------

    fn pointer_move(&mut self, x: f32, y: f32) {
        let Some(capture) = self.state.capture.clone() else {
            return;
        };
        match capture {
            Capture::Slider(id) => self.update_slider_from_x(id, x),
            Capture::Splitter(id) => self.drag_splitter(id, x, y),
            Capture::ScrollThumb { owner, grab } => self.drag_scroll_thumb(owner, y, grab),
            Capture::TextSelect(id) => self.drag_text_select(id, x),
        }
    }

    fn visible_toast_nodes(&self) -> Vec<usize> {
        let visible: Vec<usize> = self
            .frame
            .toasts
            .iter()
            .copied()
            .filter(|&idx| {
                let id = self.frame.nodes[idx].id;
                self.state
                    .node_ref(id)
                    .is_none_or(|state| !state.toast.dismissed)
            })
            .collect();
        let start = visible.len().saturating_sub(3);
        visible[start..].to_vec()
    }

    fn toast_at(&self, x: f32, y: f32) -> Option<usize> {
        self.visible_toast_nodes()
            .into_iter()
            .rev()
            .find(|&idx| self.frame.nodes[idx].rect.contains(x, y))
    }

    fn toast_action_hit(&mut self, idx: usize, x: f32, y: f32) -> Option<Id> {
        let rect = self.frame.nodes[idx].rect;
        let label = match &self.frame.nodes[idx].kind {
            NodeKind::Toast {
                action: Some((_, label)),
                ..
            } => label.clone(),
            _ => return None,
        };
        let action_id = match &self.frame.nodes[idx].kind {
            NodeKind::Toast {
                action: Some((action_id, _)),
                ..
            } => *action_id,
            _ => return None,
        };
        let (label_w, _) = text_util::measure_line(
            self.theme,
            TypeToken::BodyStrong,
            self.dpi,
            self.frame.text_scale,
            &label,
            self.text,
        );
        let hit = toast_action_rect(rect, label_w);
        hit.contains(x, y).then_some(action_id)
    }

    fn mouse_down(&mut self, button: MouseButton, x: f32, y: f32, modifiers: Modifiers) {
        // Toasts sit on top of every other layer; clicks inside a toast are consumed by it.
        if button == MouseButton::Left {
            if let Some(toast_idx) = self.toast_at(x, y) {
                if let Some(action_id) = self.toast_action_hit(toast_idx, x, y) {
                    let toast = self.frame.nodes[toast_idx].id;
                    self.state.toast_press = Some((toast, action_id));
                }
                return;
            }
        }
        match self.top_layer() {
            Top::Palette => {
                if button == MouseButton::Left {
                    self.palette_click(x, y);
                }
            }
            Top::Modal(modal) => {
                if button != MouseButton::Left {
                    return;
                }
                let (id, data_rect, close_rect, dismissible) = {
                    let node = &self.frame.nodes[modal];
                    match &node.kind {
                        NodeKind::Modal(data) => {
                            (node.id, node.rect, data.close_rect, data.dismissible)
                        }
                        _ => return,
                    }
                };
                if dismissible && close_rect.contains(x, y) {
                    self.close_modal(modal, id);
                    return;
                }
                if !data_rect.contains(x, y) {
                    if dismissible {
                        self.close_modal(modal, id);
                    }
                    return;
                }
                if let Some(idx) = hit_test_subtree(self.frame, modal, Layer::Overlay, x, y) {
                    self.press_widget(idx, x, y, modifiers);
                }
            }
            Top::Popup => {
                if button != MouseButton::Left {
                    return;
                }
                let Some(info) = self.frame.popup.clone() else {
                    return;
                };
                if let Some(item) = info
                    .items
                    .iter()
                    .find(|item| item.enabled && item.rect.contains(x, y))
                {
                    self.activate_popup_item(item.index);
                } else if !info.rect.contains(x, y) {
                    self.close_popup(true);
                }
            }
            Top::Base => {
                if button != MouseButton::Left {
                    return;
                }
                if let Some(idx) = hit_test_base(self.frame, x, y) {
                    self.press_widget(idx, x, y, modifiers);
                } else {
                    self.set_focus(None, false);
                    self.state.pressed = None;
                }
            }
        }
    }

    fn mouse_up(&mut self, button: MouseButton, x: f32, y: f32) {
        if button != MouseButton::Left {
            return;
        }
        if let Some((toast, action)) = self.state.toast_press.take() {
            // Toast actions fire on release inside the action button (dragging off cancels).
            if let Some(idx) = self.toast_at(x, y) {
                if self.frame.nodes[idx].id == toast
                    && self.toast_action_hit(idx, x, y) == Some(action)
                {
                    self.actions.push(UiAction::ToastAction { toast, action });
                }
            }
            return;
        }
        if self.state.capture.is_some() {
            self.state.capture = None;
            self.state.pressed = None;
            return;
        }
        let Some(pressed) = self.state.pressed.take() else {
            return;
        };
        // The release must land on the same widget in the active layer.
        let hit = match self.top_layer() {
            Top::Base => hit_test_base(self.frame, x, y),
            Top::Modal(modal) => hit_test_subtree(self.frame, modal, Layer::Overlay, x, y),
            _ => None,
        };
        let Some(idx) = hit else {
            return;
        };
        if self.frame.nodes[idx].id != pressed {
            return;
        }
        self.activate(idx, x, y);
    }

    fn press_widget(&mut self, idx: usize, x: f32, y: f32, modifiers: Modifiers) {
        let (id, focusable, disabled, kind) = {
            let node = &self.frame.nodes[idx];
            (node.id, node.focusable, node.disabled, kind_tag(&node.kind))
        };
        if disabled {
            return;
        }
        match kind {
            KindTag::ScrollArea => {
                self.try_scrollbar_press(idx, x, y);
            }
            KindTag::VirtualList => {
                if self.try_scrollbar_press(idx, x, y) {
                    return;
                }
                if focusable {
                    self.set_focus(Some(id), false);
                }
                let offset = self.state.node_ref(id).map_or(0.0, |s| s.scroll);
                let row_h = match &self.frame.nodes[idx].kind {
                    NodeKind::VirtualList(data) => data.row_height,
                    _ => 28.0,
                };
                let rect = self.frame.nodes[idx].rect;
                if rect.contains(x, y) {
                    let index = ((y - rect.y + offset) / row_h).floor().max(0.0) as usize;
                    let count = match &self.frame.nodes[idx].kind {
                        NodeKind::VirtualList(data) => data.item_count,
                        _ => 0,
                    };
                    if index < count {
                        self.select_list_index(idx, index, true);
                        let double = self.state.last_click_id == Some(id)
                            && self.state.last_click_index == Some(index)
                            && self
                                .now_ms
                                .saturating_sub(self.state.last_click_ms.unwrap_or(i64::MIN / 2))
                                <= self.theme.motion.double_click_ms;
                        self.state.last_click_id = Some(id);
                        self.state.last_click_index = Some(index);
                        self.state.last_click_ms = Some(self.now_ms);
                        if double {
                            self.actions.push(UiAction::ListItemActivated { id, index });
                        }
                    }
                }
            }
            KindTag::TextInput => {
                if focusable {
                    self.set_focus(Some(id), false);
                }
                let rect = self.frame.nodes[idx].rect;
                let text_x = rect.x + 8.0;
                let (hit, anchor) = {
                    let buffer = self.state.node_ref(id).and_then(|s| s.text.as_ref());
                    match buffer {
                        Some(buffer) => {
                            let hit = text_util::hit_index_logical(
                                self.theme,
                                TypeToken::Body,
                                self.dpi,
                                self.frame.text_scale,
                                &buffer.text,
                                x - text_x + buffer.scroll_x,
                                self.text,
                            );
                            (hit, buffer.anchor)
                        }
                        None => (0, 0),
                    }
                };
                let shift = modifiers.shift;
                if let Some(buffer) = self.state.node(id).text.as_mut() {
                    if !shift {
                        buffer.caret = hit;
                        buffer.anchor = hit;
                    } else {
                        let anchor = if buffer.selection().is_some() {
                            anchor
                        } else {
                            buffer.caret
                        };
                        buffer.anchor = anchor;
                        buffer.caret = hit;
                    }
                    buffer.last_edit_ms = self.now_ms;
                }
                self.state.capture = Some(Capture::TextSelect(id));
                self.state.pressed = None;
            }
            KindTag::NumericInput => {
                let rect = self.frame.nodes[idx].rect;
                let btn_w = 24.0_f32;
                let (min, max, step, decimals, value) = match &self.frame.nodes[idx].kind {
                    NodeKind::NumericInput {
                        min,
                        max,
                        step,
                        decimals,
                        value,
                        ..
                    } => (*min, *max, *step, *decimals, *value),
                    _ => (0.0, 1.0, 1.0, 2, 0.0),
                };
                let was_focused = self.state.focus == Some(id);
                if focusable {
                    self.set_focus(Some(id), false);
                }
                let minus = LRect::new(rect.right() - 2.0 * btn_w, rect.y, btn_w, rect.h);
                let plus = LRect::new(rect.right() - btn_w, rect.y, btn_w, rect.h);
                if minus.contains(x, y) || plus.contains(x, y) {
                    let dir = if plus.contains(x, y) { 1.0 } else { -1.0 };
                    let mult = if modifiers.shift { 10.0 } else { 1.0 };
                    let old = self
                        .state
                        .node_ref(id)
                        .and_then(|s| s.numeric.as_ref())
                        .map_or(value, |n| n.value);
                    let new = (old + dir * step * mult).clamp(min, max);
                    if (new - old).abs() > 1e-12 {
                        let node_state = self.state.node(id);
                        if let Some(numeric) = node_state.numeric.as_mut() {
                            numeric.value = new;
                            numeric.editing = true;
                        }
                        let _ = decimals;
                        if let Some(buffer) = node_state.text.as_mut() {
                            buffer.set_text(&format_number(new, decimals));
                            buffer.select_all();
                        }
                        self.actions
                            .push(UiAction::NumericChanged { id, value: new });
                    }
                    let _ = was_focused;
                    return;
                }
                // Text area click: place the caret.
                let text_x = rect.x + 8.0;
                let hit = {
                    let buffer = self.state.node_ref(id).and_then(|s| s.text.as_ref());
                    match buffer {
                        Some(buffer) => text_util::hit_index_logical(
                            self.theme,
                            TypeToken::Body,
                            self.dpi,
                            self.frame.text_scale,
                            &buffer.text,
                            x - text_x + buffer.scroll_x,
                            self.text,
                        ),
                        None => 0,
                    }
                };
                if let Some(buffer) = self.state.node(id).text.as_mut() {
                    buffer.caret = hit;
                    buffer.anchor = hit;
                    buffer.last_edit_ms = self.now_ms;
                }
                self.state.capture = Some(Capture::TextSelect(id));
                self.state.pressed = None;
            }
            KindTag::Slider => {
                if focusable {
                    self.set_focus(Some(id), false);
                }
                self.state.pressed = Some(id);
                self.state.capture = Some(Capture::Slider(id));
                self.update_slider_from_x(id, x);
            }
            KindTag::Splitter => {
                if focusable {
                    self.set_focus(Some(id), false);
                }
                self.state.pressed = Some(id);
                self.state.capture = Some(Capture::Splitter(id));
            }
            _ => {
                if focusable {
                    self.set_focus(Some(id), false);
                }
                if !self.state.palette_open {
                    self.state.pressed = Some(id);
                }
            }
        }
    }

    fn try_scrollbar_press(&mut self, idx: usize, x: f32, y: f32) -> bool {
        let id = self.frame.nodes[idx].id;
        let rect = self.frame.nodes[idx].rect;
        let Some((content_h, viewport_h)) = scroll_metrics(self.frame, idx) else {
            return false;
        };
        let offset = self.state.node_ref(id).map_or(0.0, |s| s.scroll);
        let Some((thumb, _)) = scrollbar_geometry(rect, content_h, viewport_h, offset, self.theme)
        else {
            return false;
        };
        let hit = thumb.expand(2.0).intersect(&rect).unwrap_or(thumb);
        if hit.contains(x, y) {
            self.state.capture = Some(Capture::ScrollThumb {
                owner: id,
                grab: y - thumb.y,
            });
            self.state.node(id).scroll_last_ms = Some(self.now_ms);
            return true;
        }
        false
    }

    fn drag_scroll_thumb(&mut self, owner: Id, pointer_y: f32, grab: f32) {
        let Some(idx) = self.frame.nodes.iter().position(|n| n.id == owner) else {
            return;
        };
        let rect = self.frame.nodes[idx].rect;
        let Some((content_h, viewport_h)) = scroll_metrics(self.frame, idx) else {
            return;
        };
        let max_scroll = (content_h - viewport_h).max(0.0);
        let track_top = rect.y + 2.0;
        let track_h = (rect.h - 4.0).max(1.0);
        let thumb_h = ((viewport_h / content_h) * track_h)
            .max(self.theme.sizes.scrollbar_min_thumb.min(track_h))
            .min(track_h);
        let travel = (track_h - thumb_h).max(1.0);
        let desired_top = (pointer_y - grab - track_top).clamp(0.0, travel);
        let new_offset = (desired_top / travel) * max_scroll;
        self.scroll_to(idx, new_offset, true);
    }

    fn scroll_to(&mut self, idx: usize, new_offset: f32, emit: bool) {
        let id = self.frame.nodes[idx].id;
        let Some((content_h, viewport_h)) = scroll_metrics(self.frame, idx) else {
            return;
        };
        let max_scroll = (content_h - viewport_h).max(0.0);
        let new_offset = if new_offset.is_finite() {
            new_offset.clamp(0.0, max_scroll)
        } else {
            0.0
        };
        let old = self.state.node_ref(id).map_or(0.0, |s| s.scroll);
        if (new_offset - old).abs() < 0.01 {
            return;
        }
        let delta = new_offset - old;
        {
            let node_state = self.state.node(id);
            node_state.scroll = new_offset;
            node_state.scroll_last_ms = Some(self.now_ms);
        }
        let children = self.frame.nodes[idx].children.clone();
        for child in children {
            translate_nodes(&mut self.frame.nodes, child, 0.0, -delta);
        }
        if emit {
            self.actions.push(UiAction::Scroll {
                id,
                offset: new_offset,
            });
        }
    }

    fn drag_text_select(&mut self, id: Id, x: f32) {
        let Some(idx) = self.frame.nodes.iter().position(|n| n.id == id) else {
            return;
        };
        let rect = self.frame.nodes[idx].rect;
        let text_x = rect.x + 8.0;
        let hit = {
            let buffer = self.state.node_ref(id).and_then(|s| s.text.as_ref());
            match buffer {
                Some(buffer) => text_util::hit_index_logical(
                    self.theme,
                    TypeToken::Body,
                    self.dpi,
                    self.frame.text_scale,
                    &buffer.text,
                    x - text_x + buffer.scroll_x,
                    self.text,
                ),
                None => return,
            }
        };
        if let Some(buffer) = self.state.node(id).text.as_mut() {
            buffer.caret = hit;
            buffer.last_edit_ms = self.now_ms;
        }
    }

    fn update_slider_from_x(&mut self, id: Id, x: f32) {
        let Some(idx) = self.frame.nodes.iter().position(|n| n.id == id) else {
            return;
        };
        let (min, max, step, track) = match &self.frame.nodes[idx].kind {
            NodeKind::Slider {
                min,
                max,
                step,
                track,
                ..
            } => (*min, *max, *step, *track),
            _ => return,
        };
        let width = track.w.max(1.0);
        let ratio = ((x - track.x) / width).clamp(0.0, 1.0);
        let raw = min + ratio * (max - min);
        let steps = ((raw - min) / step).round();
        let value = (min + steps * step).clamp(min, max);
        self.set_slider_value(id, value);
    }

    fn set_slider_value(&mut self, id: Id, value: f32) {
        let node_state = self.state.node(id);
        let Some(slider) = node_state.slider.as_mut() else {
            return;
        };
        if (slider.value - value).abs() > 1e-5 {
            slider.value = value;
            self.actions.push(UiAction::SliderChanged { id, value });
        }
    }

    fn drag_splitter(&mut self, id: Id, x: f32, y: f32) {
        let Some(idx) = self.frame.nodes.iter().position(|n| n.id == id) else {
            return;
        };
        let rect = self.frame.nodes[idx].rect;
        let new_size = match &self.frame.nodes[idx].kind {
            NodeKind::Split(data) => match data.orientation {
                Orientation::Horizontal => x - rect.x,
                Orientation::Vertical => y - rect.y,
            },
            _ => return,
        };
        self.set_splitter_size(idx, new_size);
    }

    fn set_splitter_size(&mut self, idx: usize, new_size: f32) {
        let (id, min, max) = match &self.frame.nodes[idx].kind {
            NodeKind::Split(data) => (self.frame.nodes[idx].id, data.min, data.max),
            _ => return,
        };
        let clamped = if new_size.is_finite() {
            new_size.clamp(min, max)
        } else {
            min
        };
        let node_state = self.state.node(id);
        let Some(split) = node_state.split.as_mut() else {
            return;
        };
        if (split.size - clamped).abs() > 0.01 {
            split.size = clamped;
            self.actions
                .push(UiAction::SplitterChanged { id, value: clamped });
        }
    }

    // ----- widgets activation -----------------------------------------------------------

    fn activate(&mut self, idx: usize, x: f32, y: f32) {
        let (id, kind) = (
            self.frame.nodes[idx].id,
            kind_tag(&self.frame.nodes[idx].kind),
        );
        match kind {
            KindTag::Button | KindTag::IconButton | KindTag::Swatch => {
                self.actions.push(UiAction::Clicked(id));
            }
            KindTag::Checkbox => {
                if let NodeKind::Checkbox { checked, .. } = &self.frame.nodes[idx].kind {
                    let value = !*checked;
                    self.actions.push(UiAction::Toggled { id, value });
                }
            }
            KindTag::Toggle => {
                if let NodeKind::Toggle { on, .. } = &self.frame.nodes[idx].kind {
                    let value = !*on;
                    self.actions.push(UiAction::Toggled { id, value });
                }
            }
            KindTag::Tabs => {
                let tabs = match &self.frame.nodes[idx].kind {
                    NodeKind::Tabs {
                        tabs,
                        selected,
                        vertical,
                    } => (tabs.clone(), *selected, *vertical),
                    _ => return,
                };
                let rect = self.frame.nodes[idx].rect;
                let mut clicked = tabs.1;
                if tabs.2 {
                    let row_h = self.theme.sizes.tab_height.max(1.0);
                    if y >= rect.y && y < rect.bottom() {
                        clicked = (((y - rect.y) / row_h).floor().max(0.0) as usize)
                            .min(tabs.0.len().saturating_sub(1));
                    } else {
                        return;
                    }
                } else {
                    let widths = self.tab_widths(&tabs.0);
                    let mut cursor = rect.x;
                    for (i, w) in widths.iter().enumerate() {
                        if x >= cursor && x < cursor + w {
                            clicked = i;
                            break;
                        }
                        cursor += w;
                    }
                }
                if clicked != tabs.1 {
                    self.actions
                        .push(UiAction::TabSelected { id, index: clicked });
                }
            }
            KindTag::RadioGroup => {
                let (count, selected) = match &self.frame.nodes[idx].kind {
                    NodeKind::RadioGroup { options, selected } => (options.len(), *selected),
                    _ => return,
                };
                let rect = self.frame.nodes[idx].rect;
                let row_h = self.theme.sizes.row_tree;
                if count > 0 {
                    let index = (((y - rect.y) / row_h).floor().max(0.0) as usize).min(count - 1);
                    if index != selected {
                        self.actions.push(UiAction::RadioSelected { id, index });
                    }
                }
            }
            KindTag::Dropdown => {
                if self.state.popup.as_ref().is_some_and(|p| p.owner == id) {
                    self.close_popup(true);
                } else {
                    let highlight = self.dropdown_initial_highlight(idx);
                    self.open_popup(id, PopupKind::Dropdown, highlight);
                }
            }
            KindTag::MenuButton => {
                if self.state.popup.as_ref().is_some_and(|p| p.owner == id) {
                    self.close_popup(true);
                } else {
                    let highlight = self.first_enabled_menu_item(idx);
                    self.open_popup(id, PopupKind::Menu, highlight);
                }
            }
            _ => {}
        }
    }

    fn first_enabled_menu_item(&self, owner_idx: usize) -> usize {
        let mut ordinal = 0usize;
        for &item in &self.frame.nodes[owner_idx].menu_items {
            if let NodeKind::MenuItem { label, enabled, .. } = &self.frame.nodes[item].kind {
                if label.is_some() {
                    if *enabled {
                        return ordinal;
                    }
                    ordinal += 1;
                }
            }
        }
        ordinal
    }

    fn last_enabled_menu_item(&self, owner_idx: usize) -> usize {
        let mut ordinal = 0usize;
        let mut last = 0usize;
        for &item in &self.frame.nodes[owner_idx].menu_items {
            if let NodeKind::MenuItem { label, enabled, .. } = &self.frame.nodes[item].kind {
                if label.is_some() {
                    if *enabled {
                        last = ordinal;
                    }
                    ordinal += 1;
                }
            }
        }
        last
    }

    fn tab_widths(&mut self, tabs: &[String]) -> Vec<f32> {
        let pad_x = self.theme.spacing.md;
        let min_w = self.theme.sizes.tab_min_width;
        tabs.iter()
            .map(|tab| {
                let (w, _) = text_util::measure_line(
                    self.theme,
                    TypeToken::BodyStrong,
                    self.dpi,
                    self.frame.text_scale,
                    tab,
                    self.text,
                );
                (w + 2.0 * pad_x).max(min_w)
            })
            .collect()
    }

    // ----- popup activation/navigation --------------------------------------------------

    fn dropdown_enabled_options(&self, owner_idx: usize) -> Vec<usize> {
        match &self.frame.nodes[owner_idx].kind {
            NodeKind::Dropdown {
                options, disabled, ..
            } => (0..options.len())
                .filter(|index| !disabled.contains(index))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn dropdown_initial_highlight(&self, owner_idx: usize) -> usize {
        let (selected, disabled, count) = match &self.frame.nodes[owner_idx].kind {
            NodeKind::Dropdown {
                options,
                selected,
                disabled,
                ..
            } => (*selected, disabled, options.len()),
            _ => return 0,
        };
        if count == 0 {
            return 0;
        }
        if !disabled.contains(&selected) {
            return selected;
        }
        (0..count)
            .find(|index| !disabled.contains(index))
            .unwrap_or(0)
    }

    fn activate_popup_item(&mut self, index: usize) {
        let Some(info) = self.frame.popup.clone() else {
            return;
        };
        match info.kind {
            PopupKind::Dropdown => {
                if index >= info.option_count {
                    return;
                }
                if let Some(node) = self.frame.nodes.get(info.owner)
                    && let NodeKind::Dropdown { disabled, .. } = &node.kind
                    && disabled.contains(&index)
                {
                    return;
                }
                self.close_popup(false);
                self.actions.push(UiAction::DropdownSelected {
                    id: info.owner_id,
                    index,
                });
                self.state.focus = Some(info.owner_id);
                self.state.focus_visible = true;
            }
            PopupKind::Menu => {
                let Some(item) = info
                    .items
                    .iter()
                    .find(|item| item.index == index && item.enabled)
                    .copied()
                else {
                    return;
                };
                let (item_id, keep_open) = item
                    .node
                    .and_then(|node| self.frame.nodes.get(node))
                    .map(|node| {
                        (
                            Some(node.id),
                            matches!(
                                &node.kind,
                                NodeKind::MenuItem {
                                    keep_open: true,
                                    ..
                                }
                            ),
                        )
                    })
                    .unwrap_or((None, false));
                if !keep_open {
                    self.close_popup(false);
                }
                if let Some(item_id) = item_id {
                    self.actions.push(UiAction::Clicked(item_id));
                }
            }
        }
    }

    /// Moves the popup highlight by `delta` selectable entries (wrapping). Dropdowns navigate
    /// over the full option range (not only the visible window) and rebuild the popup geometry
    /// so the window scrolls with the highlight.
    fn move_popup_highlight(&mut self, delta: i32) {
        let Some(info) = self.frame.popup.clone() else {
            return;
        };
        let dropdown_selectable = if info.kind == PopupKind::Dropdown {
            self.dropdown_enabled_options(info.owner)
        } else {
            Vec::new()
        };
        let Some(popup) = self.state.popup.as_mut() else {
            return;
        };
        match info.kind {
            PopupKind::Dropdown => {
                let selectable = dropdown_selectable;
                if selectable.is_empty() {
                    return;
                }
                let current = selectable.iter().position(|&i| i == popup.highlight);
                let len = selectable.len() as i32;
                let next = match current {
                    Some(pos) => (pos as i32 + delta).rem_euclid(len),
                    None => {
                        if delta >= 0 {
                            0
                        } else {
                            len - 1
                        }
                    }
                };
                popup.highlight = selectable[next as usize];
            }
            PopupKind::Menu => {
                let selectable: Vec<usize> = info
                    .items
                    .iter()
                    .filter(|item| item.enabled)
                    .map(|item| item.index)
                    .collect();
                if selectable.is_empty() {
                    return;
                }
                let current = selectable.iter().position(|&i| i == popup.highlight);
                let len = selectable.len() as i32;
                let next = match current {
                    Some(pos) => (pos as i32 + delta).rem_euclid(len),
                    None => {
                        if delta >= 0 {
                            0
                        } else {
                            len - 1
                        }
                    }
                };
                popup.highlight = selectable[next as usize];
            }
        }
        self.rebuild_popup();
    }

    fn set_popup_extreme(&mut self, last: bool) {
        let Some(info) = self.frame.popup.clone() else {
            return;
        };
        let dropdown_chosen = if info.kind == PopupKind::Dropdown {
            let selectable = self.dropdown_enabled_options(info.owner);
            if last {
                selectable.last().copied()
            } else {
                selectable.first().copied()
            }
        } else {
            None
        };
        let Some(popup) = self.state.popup.as_mut() else {
            return;
        };
        match info.kind {
            PopupKind::Dropdown => {
                if let Some(index) = dropdown_chosen {
                    popup.highlight = index;
                }
            }
            PopupKind::Menu => {
                let item = if last {
                    info.items.iter().rev().find(|item| item.enabled)
                } else {
                    info.items.iter().find(|item| item.enabled)
                };
                if let Some(item) = item {
                    popup.highlight = item.index;
                }
            }
        }
        self.rebuild_popup();
    }

    fn popup_key(&mut self, key: Key, modifiers: Modifiers) {
        match key {
            Key::Escape => self.close_popup(true),
            Key::Up => self.move_popup_highlight(-1),
            Key::Down => self.move_popup_highlight(1),
            Key::PageUp => {
                let page = self
                    .frame
                    .popup
                    .as_ref()
                    .map_or(1, |info| info.items.len().max(1) as i32);
                self.move_popup_highlight(-page);
            }
            Key::PageDown => {
                let page = self
                    .frame
                    .popup
                    .as_ref()
                    .map_or(1, |info| info.items.len().max(1) as i32);
                self.move_popup_highlight(page);
            }
            Key::Home => self.set_popup_extreme(false),
            Key::End => self.set_popup_extreme(true),
            Key::Enter | Key::Space => {
                let Some(info) = self.frame.popup.clone() else {
                    return;
                };
                let Some(highlight) = self.state.popup.as_ref().map(|p| p.highlight) else {
                    return;
                };
                let enabled = match info.kind {
                    PopupKind::Dropdown => {
                        highlight < info.option_count
                            && self
                                .dropdown_enabled_options(info.owner)
                                .contains(&highlight)
                    }
                    PopupKind::Menu => info
                        .items
                        .iter()
                        .any(|item| item.index == highlight && item.enabled),
                };
                if enabled {
                    self.activate_popup_item(highlight);
                }
            }
            Key::Tab => {
                self.close_popup(true);
            }
            _ => {
                let _ = modifiers;
            }
        }
    }

    // ----- modal ------------------------------------------------------------------------

    /// Moves focus to an existing widget and initialises focus-time state (text focus value,
    /// numeric editing mode) as if the widget had been focused through set_focus.
    fn focus_restored(&mut self, id: Id) {
        self.state.focus = Some(id);
        self.focus_widget(id);
        self.state.focus_visible = true;
    }

    fn close_modal(&mut self, modal_idx: usize, modal_id: Id) {
        // A popup opened from inside this modal closes silently with it.
        let popup_inside = self.frame.popup.as_ref().is_some_and(|info| {
            info.owner == modal_idx || is_descendant(self.frame, info.owner, modal_idx)
        });
        if popup_inside {
            self.close_popup_silent();
        }
        self.state.dismissed_modal = Some((self.state.frame, modal_id));
        self.state.last_modals.retain(|id| *id != modal_id);
        self.actions.push(UiAction::ModalClosed(modal_id));
        let remaining = self.active_modal();
        let restore = self.state.modal_restore_focus.take();
        self.state.focus = None;
        if let Some(restore) = restore {
            if let Some(restore_idx) = (0..self.frame.nodes.len()).find(|&i| {
                self.frame.nodes[i].id == restore
                    && self.frame.nodes[i].focusable
                    && !self.frame.nodes[i].disabled
            }) {
                let allowed = match remaining {
                    Some(outer) => {
                        restore_idx == outer || is_descendant(self.frame, restore_idx, outer)
                    }
                    None => self.frame.nodes[restore_idx].layer == Layer::Base,
                };
                if allowed {
                    self.focus_restored(restore);
                    return;
                }
            }
        }
        let fallback = match remaining {
            Some(outer) => {
                let order = self.frame.focus_order(outer, false, Layer::Overlay);
                order.first().map(|&idx| self.frame.nodes[idx].id)
            }
            None => {
                let order = self.frame.focus_order(self.frame.root, true, Layer::Base);
                order.first().map(|&idx| self.frame.nodes[idx].id)
            }
        };
        self.state.focus = None;
        if let Some(fallback) = fallback {
            self.focus_restored(fallback);
        } else {
            self.state.focus_visible = true;
        }
    }

    fn restore_focus_after_overlay(&mut self) {
        let restore = self.state.modal_restore_focus.take();
        let outer = self.active_modal();
        if let Some(restore) = restore {
            if let Some(restore_idx) = (0..self.frame.nodes.len()).find(|&i| {
                self.frame.nodes[i].id == restore
                    && self.frame.nodes[i].focusable
                    && !self.frame.nodes[i].disabled
            }) {
                let allowed = match outer {
                    Some(outer) => {
                        restore_idx == outer || is_descendant(self.frame, restore_idx, outer)
                    }
                    None => self.frame.nodes[restore_idx].layer == Layer::Base,
                };
                if allowed {
                    self.focus_restored(restore);
                    return;
                }
            }
        }
        self.state.focus_visible = true;
    }

    // ----- keyboard ---------------------------------------------------------------------

    fn key_down(&mut self, key: Key, modifiers: Modifiers, repeat: bool) {
        // Ctrl+K opens the command palette from anywhere except while it is already open or a
        // modal dialog is active.
        let ctrl_only = modifiers == Modifiers::NONE.with_ctrl();
        if ctrl_only
            && char_key(key, 'k')
            && !self.state.palette_open
            && self.active_modal().is_none()
        {
            self.open_palette();
            return;
        }
        match self.top_layer() {
            Top::Palette => self.palette_key(key, modifiers, repeat),
            Top::Modal(_) => self.modal_key(key, modifiers, repeat),
            Top::Popup => self.popup_key(key, modifiers),
            Top::Base => self.base_key(key, modifiers, repeat),
        }
    }

    fn base_key(&mut self, key: Key, modifiers: Modifiers, repeat: bool) {
        if key == Key::Escape {
            // Escape hides any visible tooltip and restarts the hover dwell.
            self.suppress_tooltips();
        }
        let focused_idx = self.state.focus.and_then(|focus| {
            self.frame
                .nodes
                .iter()
                .position(|node| node.id == focus && node.layer == Layer::Base)
        });
        let focused_input = focused_idx.is_some_and(|idx| {
            matches!(
                self.frame.nodes[idx].kind,
                NodeKind::TextInput { .. } | NodeKind::NumericInput { .. }
            )
        });
        if let Some(idx) = focused_idx {
            if focused_input {
                if self.text_widget_key(idx, key, modifiers, repeat) {
                    return;
                }
            }
        }
        // Command shortcuts.
        let allow_shortcut = !focused_input || modifiers.ctrl || modifiers.alt || is_f_key(key);
        if allow_shortcut {
            if let Some(command) = self.commands.match_shortcut(key, modifiers) {
                let id = command.id.clone();
                self.actions.push(UiAction::Command(id));
                return;
            }
        }
        if key == Key::Tab {
            self.move_focus(modifiers.shift, None);
            return;
        }
        if let Some(idx) = focused_idx {
            if !focused_input && self.widget_key(idx, key, modifiers, repeat) {
                return;
            }
        }
        if focused_input
            && !modifiers.ctrl
            && !modifiers.alt
            && !is_f_key(key)
            && !matches!(key, Key::Tab | Key::Escape)
        {
            // Swallow printable keys while editing text; characters arrive via TextInput.
            return;
        }
        let _ = repeat;
    }

    fn modal_key(&mut self, key: Key, modifiers: Modifiers, repeat: bool) {
        let Some(modal) = self.active_modal() else {
            return;
        };
        let modal_id = self.frame.nodes[modal].id;
        let dismissible = match &self.frame.nodes[modal].kind {
            NodeKind::Modal(data) => data.dismissible,
            _ => false,
        };
        let focused_idx = self.state.focus.and_then(|focus| {
            (0..self.frame.nodes.len()).find(|&i| {
                self.frame.nodes[i].id == focus
                    && (i == modal || is_descendant(self.frame, i, modal))
            })
        });
        let focused_input = focused_idx.is_some_and(|idx| {
            matches!(
                self.frame.nodes[idx].kind,
                NodeKind::TextInput { .. } | NodeKind::NumericInput { .. }
            )
        });
        // Focused text / numeric inputs consume editing keys inside dialogs, including Escape
        // (which reverts the field's uncommitted/unfocused value instead of closing the dialog).
        if let Some(idx) = focused_idx {
            if focused_input && self.text_widget_key(idx, key, modifiers, repeat) {
                return;
            }
        }
        if key == Key::Escape {
            if dismissible {
                self.close_modal(modal, modal_id);
            }
            return;
        }
        if key == Key::Tab {
            self.move_focus(modifiers.shift, Some(modal));
            return;
        }
        if let Some(idx) = focused_idx {
            if focused_input {
                // Remaining keys (e.g. Ctrl+chords, F-keys) do nothing: global shortcuts are
                // suppressed while a modal dialog is active.
            } else {
                self.widget_key(idx, key, modifiers, repeat);
            }
        }
    }

    fn move_focus(&mut self, backwards: bool, modal: Option<usize>) {
        let (order, layer) = match modal {
            Some(modal) => (
                self.frame.focus_order(modal, false, Layer::Overlay),
                Layer::Overlay,
            ),
            None => (
                self.frame.focus_order(self.frame.root, true, Layer::Base),
                Layer::Base,
            ),
        };
        if order.is_empty() {
            if layer == Layer::Base {
                self.set_focus(None, true);
            }
            return;
        }
        let current = self.state.focus.and_then(|focus| {
            order
                .iter()
                .position(|&idx| self.frame.nodes[idx].id == focus)
        });
        let len = order.len() as i32;
        let next = match current {
            Some(pos) => {
                let delta = if backwards { -1 } else { 1 };
                (pos as i32 + delta).rem_euclid(len) as usize
            }
            None => {
                if backwards {
                    order.len() - 1
                } else {
                    0
                }
            }
        };
        let target = self.frame.nodes[order[next]].id;
        self.set_focus(Some(target), true);
    }

    fn widget_key(&mut self, idx: usize, key: Key, modifiers: Modifiers, repeat: bool) -> bool {
        let id = self.frame.nodes[idx].id;
        if self.frame.nodes[idx].disabled {
            return false;
        }
        let tag = kind_tag(&self.frame.nodes[idx].kind);
        match tag {
            KindTag::TextInput | KindTag::NumericInput => true,
            KindTag::Button | KindTag::IconButton | KindTag::Swatch => {
                if matches!(key, Key::Enter | Key::Space) {
                    if !repeat {
                        self.actions.push(UiAction::Clicked(id));
                    }
                    true
                } else {
                    false
                }
            }
            KindTag::Checkbox => {
                if let NodeKind::Checkbox { checked, .. } = &self.frame.nodes[idx].kind {
                    if key == Key::Space {
                        if !repeat {
                            let value = !*checked;
                            self.actions.push(UiAction::Toggled { id, value });
                        }
                        return true;
                    }
                }
                false
            }
            KindTag::Toggle => {
                if let NodeKind::Toggle { on, .. } = &self.frame.nodes[idx].kind {
                    if key == Key::Space {
                        if !repeat {
                            let value = !*on;
                            self.actions.push(UiAction::Toggled { id, value });
                        }
                        return true;
                    }
                }
                false
            }
            KindTag::Tabs => {
                let (tabs, selected) = match &self.frame.nodes[idx].kind {
                    NodeKind::Tabs { tabs, selected, .. } => (tabs.clone(), *selected),
                    _ => return false,
                };
                if tabs.is_empty() {
                    return false;
                }
                let len = tabs.len() as i32;
                let next = match key {
                    Key::Left | Key::Up => Some((selected as i32 - 1).rem_euclid(len) as usize),
                    Key::Right | Key::Down => Some((selected as i32 + 1).rem_euclid(len) as usize),
                    Key::Home => Some(0),
                    Key::End => Some(tabs.len() - 1),
                    _ => None,
                };
                if let Some(next) = next {
                    if next != selected {
                        self.actions.push(UiAction::TabSelected { id, index: next });
                    }
                    true
                } else {
                    false
                }
            }
            KindTag::RadioGroup => {
                let (count, selected) = match &self.frame.nodes[idx].kind {
                    NodeKind::RadioGroup { options, selected } => (options.len(), *selected),
                    _ => return false,
                };
                if count == 0 {
                    return false;
                }
                let len = count as i32;
                let next = match key {
                    Key::Left | Key::Up => Some((selected as i32 - 1).rem_euclid(len) as usize),
                    Key::Right | Key::Down => Some((selected as i32 + 1).rem_euclid(len) as usize),
                    Key::Home => Some(0),
                    Key::End => Some(count - 1),
                    _ => None,
                };
                if let Some(next) = next {
                    if next != selected {
                        self.actions
                            .push(UiAction::RadioSelected { id, index: next });
                    }
                    true
                } else {
                    false
                }
            }
            KindTag::Dropdown => {
                if matches!(key, Key::Space | Key::Enter | Key::Down | Key::Up) && !repeat {
                    let highlight = self.dropdown_initial_highlight(idx);
                    self.open_popup(id, PopupKind::Dropdown, highlight);
                    true
                } else {
                    false
                }
            }
            KindTag::MenuButton => {
                if matches!(key, Key::Space | Key::Enter | Key::Down) && !repeat {
                    let highlight = self.first_enabled_menu_item(idx);
                    self.open_popup(id, PopupKind::Menu, highlight);
                    true
                } else if key == Key::Up && !repeat {
                    let highlight = self.last_enabled_menu_item(idx);
                    self.open_popup(id, PopupKind::Menu, highlight);
                    true
                } else {
                    false
                }
            }
            KindTag::Slider => {
                let (min, max, step, node_value) = match &self.frame.nodes[idx].kind {
                    NodeKind::Slider {
                        min,
                        max,
                        step,
                        value,
                        ..
                    } => (*min, *max, *step, *value),
                    _ => return false,
                };
                // Use the effective value so several key events batched in one frame accumulate.
                let value = self
                    .state
                    .node_ref(id)
                    .and_then(|state| state.slider.as_ref())
                    .map_or(node_value, |slider| slider.value);
                let mult = if modifiers.shift { 10.0 } else { 1.0 };
                let new_value = match key {
                    Key::Left | Key::Down => Some(value - step * mult),
                    Key::Right | Key::Up => Some(value + step * mult),
                    Key::PageDown => Some(value - (max - min) * 0.1),
                    Key::PageUp => Some(value + (max - min) * 0.1),
                    Key::Home => Some(min),
                    Key::End => Some(max),
                    _ => None,
                };
                if let Some(new_value) = new_value {
                    let snapped = if matches!(key, Key::Left | Key::Down | Key::Right | Key::Up) {
                        new_value
                    } else {
                        min + ((new_value - min) / step).round() * step
                    };
                    let clamped = snapped.clamp(min, max);
                    self.set_slider_value(id, clamped);
                    true
                } else {
                    false
                }
            }
            KindTag::VirtualList => {
                let (count, row_h, viewport_h) = match &self.frame.nodes[idx].kind {
                    NodeKind::VirtualList(data) => {
                        (data.item_count, data.row_height, data.viewport_h)
                    }
                    _ => return false,
                };
                if count == 0 {
                    return false;
                }
                let selected = self
                    .state
                    .node_ref(id)
                    .and_then(|s| s.list.as_ref())
                    .and_then(|l| l.selected);
                let page = ((viewport_h / row_h).floor() as usize)
                    .max(1)
                    .saturating_sub(1)
                    .max(1);
                let target = match key {
                    Key::Up => Some(match selected {
                        Some(s) => s.saturating_sub(1),
                        None => 0,
                    }),
                    Key::Down => Some(match selected {
                        Some(s) => (s + 1).min(count - 1),
                        None => 0,
                    }),
                    Key::PageUp => Some(selected.unwrap_or(0).saturating_sub(page)),
                    Key::PageDown => Some((selected.unwrap_or(0) + page).min(count - 1)),
                    Key::Home => Some(0),
                    Key::End => Some(count - 1),
                    Key::Enter => {
                        if let Some(s) = selected {
                            if !repeat {
                                self.actions
                                    .push(UiAction::ListItemActivated { id, index: s });
                            }
                        }
                        return true;
                    }
                    _ => None,
                };
                if let Some(target) = target {
                    self.select_list_index(idx, target, true);
                    true
                } else {
                    false
                }
            }
            KindTag::Splitter => {
                let (min, max, node_size, default_size) = match &self.frame.nodes[idx].kind {
                    NodeKind::Split(data) => (data.min, data.max, data.size, data.default_size),
                    _ => return false,
                };
                // Use the effective size so several key events batched in one frame accumulate.
                let size = self
                    .state
                    .node_ref(id)
                    .and_then(|state| state.split.as_ref())
                    .map_or(node_size, |split| split.size);
                let step = if modifiers.shift { 32.0 } else { 8.0 };
                let new_size = match key {
                    Key::Left | Key::Up => Some(size - step),
                    Key::Right | Key::Down => Some(size + step),
                    Key::Home => Some(min),
                    Key::End => Some(max),
                    Key::Enter => Some(default_size),
                    _ => None,
                };
                if let Some(new_size) = new_size {
                    self.set_splitter_size(idx, new_size);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn select_list_index(&mut self, list_idx: usize, index: usize, emit: bool) {
        let id = self.frame.nodes[list_idx].id;
        let (count, row_h, viewport_h, content_h) = match &self.frame.nodes[list_idx].kind {
            NodeKind::VirtualList(data) => (
                data.item_count,
                data.row_height,
                data.viewport_h,
                data.content_h,
            ),
            _ => return,
        };
        if index >= count {
            return;
        }
        let previous = {
            let node_state = self.state.node(id);
            let list = node_state.list.get_or_insert_with(Default::default);
            let prev = list.selected;
            list.selected = Some(index);
            prev
        };
        if emit && previous != Some(index) {
            self.actions.push(UiAction::ListSelected { id, index });
        }
        // Scroll the selected row into view immediately.
        let offset = self.state.node_ref(id).map_or(0.0, |s| s.scroll);
        let top = (index as f32) * row_h;
        let bottom = top + row_h;
        let mut new_offset = offset;
        if top < offset {
            new_offset = top;
        } else if bottom > offset + viewport_h {
            new_offset = bottom - viewport_h;
        }
        let max_scroll = (content_h - viewport_h).max(0.0);
        let new_offset = new_offset.clamp(0.0, max_scroll);
        if (new_offset - offset).abs() > 0.01 {
            self.scroll_to(list_idx, new_offset, true);
        }
    }

    fn text_widget_key(
        &mut self,
        idx: usize,
        key: Key,
        modifiers: Modifiers,
        repeat: bool,
    ) -> bool {
        let id = self.frame.nodes[idx].id;
        let is_numeric = matches!(self.frame.nodes[idx].kind, NodeKind::NumericInput { .. });
        if key == Key::Tab {
            return false;
        }
        if is_numeric && matches!(key, Key::Up | Key::Down) {
            if !repeat {
                let (min, max, step, decimals) = match &self.frame.nodes[idx].kind {
                    NodeKind::NumericInput {
                        min,
                        max,
                        step,
                        decimals,
                        ..
                    } => (*min, *max, *step, *decimals),
                    _ => (0.0, 1.0, 1.0, 2),
                };
                let mult = if modifiers.shift { 10.0 } else { 1.0 };
                let dir = if key == Key::Up { 1.0 } else { -1.0 };
                let old = self
                    .state
                    .node_ref(id)
                    .and_then(|s| s.numeric.as_ref())
                    .map_or(0.0, |n| n.value);
                let new = (old + dir * step * mult).clamp(min, max);
                if (new - old).abs() > 1e-12 {
                    let node_state = self.state.node(id);
                    if let Some(numeric) = node_state.numeric.as_mut() {
                        numeric.value = new;
                        numeric.editing = true;
                    }
                    if let Some(buffer) = node_state.text.as_mut() {
                        buffer.set_text(&format_number(new, decimals));
                        buffer.select_all();
                    }
                    self.actions
                        .push(UiAction::NumericChanged { id, value: new });
                }
            }
            return true;
        }
        let Some(mut buffer) = self.state.node(id).text.take() else {
            return false;
        };
        let result = self.apply_edit_key(&mut buffer, key, modifiers, is_numeric);
        if result.cancelled {
            if is_numeric {
                let (decimals, value) = {
                    let node_state = self.state.node_ref(id);
                    let decimals = match &self.frame.nodes[idx].kind {
                        NodeKind::NumericInput { decimals, .. } => *decimals,
                        _ => 2,
                    };
                    let value = node_state
                        .and_then(|s| s.numeric.as_ref())
                        .map_or(0.0, |n| n.value);
                    (decimals, value)
                };
                let committed = format_number(value, decimals);
                if buffer.text == committed {
                    // Nothing uncommitted to revert: Escape is not consumed (a modal closes).
                    self.state.node(id).text = Some(buffer);
                    return false;
                }
                buffer.set_text(&committed);
                buffer.clear_selection();
                if let Some(numeric) = self.state.node(id).numeric.as_mut() {
                    numeric.editing = true;
                }
                self.actions.push(UiAction::TextCancelled {
                    id,
                    text: buffer.text.clone(),
                });
            } else {
                if buffer.focus_text.is_none() {
                    // Nothing to revert (already at the focus-time value): do not consume Escape
                    // so a surrounding modal dialog can close.
                    self.state.node(id).text = Some(buffer);
                    return false;
                }
                let reverted = buffer.revert();
                let text = buffer.text.clone();
                self.actions.push(UiAction::TextCancelled {
                    id,
                    text: text.clone(),
                });
                if reverted {
                    self.actions.push(UiAction::TextChanged { id, text });
                }
            }
        } else if result.submitted {
            if is_numeric {
                let (min, max, decimals) = match self.frame.nodes[idx].kind {
                    NodeKind::NumericInput {
                        min, max, decimals, ..
                    } => (min, max, decimals),
                    _ => (0.0, 1.0, 2),
                };
                let old = self
                    .state
                    .node_ref(id)
                    .and_then(|s| s.numeric.as_ref())
                    .map_or(0.0, |n| n.value);
                let parsed = buffer
                    .text
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite());
                let committed = parsed.map_or(old, |v| v.clamp(min, max));
                if (committed - old).abs() > 1e-12 {
                    if let Some(numeric) = self.state.node(id).numeric.as_mut() {
                        numeric.value = committed;
                    }
                    self.actions.push(UiAction::NumericChanged {
                        id,
                        value: committed,
                    });
                }
                buffer.set_text(&format_number(committed, decimals));
                buffer.select_all();
                self.actions.push(UiAction::TextSubmitted {
                    id,
                    text: buffer.text.clone(),
                });
            } else {
                self.actions.push(UiAction::TextSubmitted {
                    id,
                    text: buffer.text.clone(),
                });
            }
        } else if result.changed && !is_numeric {
            self.actions.push(UiAction::TextChanged {
                id,
                text: buffer.text.clone(),
            });
        }
        self.state.node(id).text = Some(buffer);
        result.consumed || result.changed || result.submitted || result.cancelled
    }

    fn apply_edit_key(
        &mut self,
        buffer: &mut TextBuffer,
        key: Key,
        modifiers: Modifiers,
        numeric: bool,
    ) -> EditResult {
        let ctrl = modifiers.ctrl && !modifiers.alt;
        let shift = modifiers.shift;
        let mut result = EditResult::none();
        if ctrl {
            if char_key(key, 'a') {
                buffer.select_all();
                result.consumed = true;
                return result;
            }
            if char_key(key, 'c') {
                buffer.copy(self.clipboard);
                result.consumed = true;
                return result;
            }
            if char_key(key, 'x') {
                if buffer.cut(self.clipboard, self.now_ms) {
                    result.changed = true;
                }
                result.consumed = true;
                return result;
            }
            if char_key(key, 'v') {
                if numeric {
                    if let Some(text) = self.clipboard.get_text() {
                        let filtered: String = text
                            .chars()
                            .filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
                            .collect();
                        if !filtered.is_empty() && buffer.insert(&filtered, self.now_ms) {
                            result.changed = true;
                        }
                    }
                } else if buffer.paste(self.clipboard, self.now_ms) {
                    result.changed = true;
                }
                result.consumed = true;
                return result;
            }
            if char_key(key, 'z') {
                let done = if shift { buffer.redo() } else { buffer.undo() };
                if done {
                    result.changed = true;
                }
                result.consumed = true;
                return result;
            }
            if char_key(key, 'y') {
                if buffer.redo() {
                    result.changed = true;
                }
                result.consumed = true;
                return result;
            }
        }
        match key {
            Key::Left => {
                buffer.move_left(shift, ctrl);
                result.consumed = true;
            }
            Key::Right => {
                buffer.move_right(shift, ctrl);
                result.consumed = true;
            }
            Key::Home => {
                buffer.move_home(shift);
                result.consumed = true;
            }
            Key::End => {
                buffer.move_end(shift);
                result.consumed = true;
            }
            Key::Backspace => {
                let changed = if ctrl {
                    buffer.backspace_word(self.now_ms)
                } else {
                    buffer.backspace(self.now_ms)
                };
                result.changed = changed;
                result.consumed = true;
            }
            Key::Delete => {
                let changed = if ctrl {
                    buffer.delete_word(self.now_ms)
                } else {
                    buffer.delete(self.now_ms)
                };
                result.changed = changed;
                result.consumed = true;
            }
            Key::Escape => {
                result.consumed = true;
                result.cancelled = true;
            }
            Key::Enter => {
                result.consumed = true;
                result.submitted = true;
            }
            Key::Tab | Key::Up | Key::Down => {}
            _ => {
                // Single keys / function keys: callers decide whether a shortcut may fire.
                if !ctrl && !modifiers.alt && !is_f_key(key) && !matches!(key, Key::F1) {
                    // Swallow printable characters (they arrive through TextInput).
                    result.consumed = true;
                }
            }
        }
        result
    }

    fn text_input(&mut self, text: &str) {
        match self.top_layer() {
            Top::Palette => {
                let mut buffer = std::mem::take(&mut self.state.palette);
                if buffer.insert(text, self.now_ms) {
                    self.state.palette_selected = 0;
                }
                self.state.palette = buffer;
            }
            Top::Modal(modal) => {
                if let Some(focus) = self.state.focus {
                    if let Some(idx) = (0..self.frame.nodes.len()).find(|&i| {
                        self.frame.nodes[i].id == focus
                            && (i == modal || is_descendant(self.frame, i, modal))
                    }) {
                        self.insert_into_widget(idx, text);
                    }
                }
            }
            Top::Popup => {}
            Top::Base => {
                if let Some(focus) = self.state.focus {
                    if let Some(idx) = self
                        .frame
                        .nodes
                        .iter()
                        .position(|n| n.id == focus && n.layer == Layer::Base)
                    {
                        self.insert_into_widget(idx, text);
                    }
                }
            }
        }
    }

    fn insert_into_widget(&mut self, idx: usize, text: &str) {
        let id = self.frame.nodes[idx].id;
        match kind_tag(&self.frame.nodes[idx].kind) {
            KindTag::TextInput => {
                let Some(mut buffer) = self.state.node(id).text.take() else {
                    return;
                };
                let changed = buffer.insert(text, self.now_ms);
                let full = buffer.text.clone();
                self.state.node(id).text = Some(buffer);
                if changed {
                    self.actions.push(UiAction::TextChanged { id, text: full });
                }
            }
            KindTag::NumericInput => {
                let filtered: String = text
                    .chars()
                    .filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
                    .collect();
                if filtered.is_empty() {
                    return;
                }
                if let Some(buffer) = self.state.node(id).text.as_mut() {
                    buffer.insert(&filtered, self.now_ms);
                }
            }
            _ => {}
        }
    }

    // ----- command palette --------------------------------------------------------------

    fn open_palette(&mut self) {
        if self.state.palette_open {
            return;
        }
        self.close_popup_silent();
        self.state.palette_open = true;
        self.state.palette_restore_focus = self.state.focus;
        self.state.palette = TextBuffer::new();
        self.state.palette_selected = 0;
        self.state.focus_visible = true;
        self.suppress_tooltips();
    }

    fn close_palette(&mut self) {
        if !self.state.palette_open {
            return;
        }
        self.state.palette_open = false;
        let restore = self.state.palette_restore_focus.take();
        if let Some(restore) = restore {
            if self.frame.nodes.iter().any(|node| {
                node.id == restore && node.focusable && !node.disabled && node.layer == Layer::Base
            }) {
                self.state.focus = Some(restore);
            }
        }
        self.state.focus_visible = true;
    }

    fn palette_results(&self) -> Vec<crate::command::CommandSpec> {
        self.commands
            .filter(&self.state.palette.text)
            .into_iter()
            .cloned()
            .collect()
    }

    fn palette_key(&mut self, key: Key, modifiers: Modifiers, _repeat: bool) {
        let results = self.palette_results();
        let len = results.len();
        let current = if len == 0 {
            0
        } else {
            self.state.palette_selected.min(len - 1)
        };
        match key {
            Key::Escape => {
                self.close_palette();
                return;
            }
            Key::Enter => {
                if let Some(command) = results.get(current) {
                    let id = command.id.clone();
                    self.close_palette();
                    self.actions.push(UiAction::Command(id));
                }
                return;
            }
            Key::Tab => return,
            Key::Up => {
                if len > 0 {
                    self.state.palette_selected = if current == 0 { len - 1 } else { current - 1 };
                }
                return;
            }
            Key::Down => {
                if len > 0 {
                    self.state.palette_selected = if current + 1 >= len { 0 } else { current + 1 };
                }
                return;
            }
            Key::PageUp => {
                if len > 0 {
                    let step = 8.min(len);
                    self.state.palette_selected = (current + len - step) % len;
                }
                return;
            }
            Key::PageDown => {
                if len > 0 {
                    let step = 8.min(len);
                    self.state.palette_selected = (current + step) % len;
                }
                return;
            }
            Key::Home => {
                self.state.palette_selected = 0;
                return;
            }
            Key::End => {
                if len > 0 {
                    self.state.palette_selected = len - 1;
                }
                return;
            }
            _ => {}
        }
        let mut buffer = std::mem::take(&mut self.state.palette);
        let before = buffer.text.clone();
        let result = self.apply_edit_key(&mut buffer, key, modifiers, false);
        let after = buffer.text.clone();
        self.state.palette = buffer;
        if before != after || result.changed {
            self.state.palette_selected = 0;
        }
        let _ = result.consumed;
    }

    fn palette_click(&mut self, x: f32, y: f32) {
        let results = self.palette_results();
        let selected = if results.is_empty() {
            0
        } else {
            self.state.palette_selected.min(results.len() - 1)
        };
        let layout = palette_layout(self.frame.bounds, self.theme, results.len(), selected);
        if !layout.panel.contains(x, y) {
            self.close_palette();
            return;
        }
        if layout.results.contains(x, y) && !layout.empty {
            let slot = ((y - layout.results.y) / layout.row_h).floor().max(0.0) as usize;
            if slot < layout.visible_rows {
                let index = layout.window_start + slot;
                if let Some(command) = results.get(index) {
                    let id = command.id.clone();
                    self.close_palette();
                    self.actions.push(UiAction::Command(id));
                }
            }
        }
    }

    // ----- wheel ------------------------------------------------------------------------

    fn wheel(&mut self, x: f32, y: f32, delta_y: f32) {
        if !delta_y.is_finite() || delta_y == 0.0 {
            return;
        }
        match self.top_layer() {
            Top::Modal(modal) => {
                // A virtual list or scroll area inside the dialog scrolls under the pointer
                // before the dialog body itself takes the wheel.
                if let Some(hit) = hit_test_subtree(self.frame, modal, Layer::Overlay, x, y) {
                    let mut cursor = Some(hit);
                    while let Some(idx) = cursor {
                        if matches!(
                            self.frame.nodes[idx].kind,
                            NodeKind::ScrollArea(_) | NodeKind::VirtualList(_)
                        ) {
                            let id = self.frame.nodes[idx].id;
                            let offset = self.state.node_ref(id).map_or(0.0, |s| s.scroll);
                            self.scroll_to(idx, offset - delta_y, true);
                            return;
                        }
                        if idx == modal {
                            break;
                        }
                        cursor = self.frame.nodes[idx].parent;
                    }
                }
                let (id, max_scroll) = match &self.frame.nodes[modal].kind {
                    NodeKind::Modal(data) => (self.frame.nodes[modal].id, data.max_scroll),
                    _ => return,
                };
                if max_scroll <= 0.0 {
                    return;
                }
                let old = self.state.node_ref(id).map_or(0.0, |s| s.scroll);
                let new = (old - delta_y).clamp(0.0, max_scroll);
                if (new - old).abs() > 0.01 {
                    let delta = new - old;
                    if let Some(node_state) = self.state.nodes.get_mut(&id) {
                        node_state.scroll = new;
                    }
                    let children = self.frame.nodes[modal].children.clone();
                    for child in children {
                        translate_nodes(&mut self.frame.nodes, child, 0.0, -delta);
                    }
                    if let NodeKind::Modal(data) = &mut self.frame.nodes[modal].kind {
                        data.scroll = new;
                    }
                }
            }
            Top::Base => {
                let Some(hit) = hit_test_base(self.frame, x, y) else {
                    return;
                };
                // Innermost scrollable ancestor (or the hit node itself).
                let mut target = None;
                let mut cursor = Some(hit);
                while let Some(idx) = cursor {
                    if matches!(
                        self.frame.nodes[idx].kind,
                        NodeKind::ScrollArea(_) | NodeKind::VirtualList(_)
                    ) {
                        target = Some(idx);
                        break;
                    }
                    cursor = self.frame.nodes[idx].parent;
                }
                if let Some(idx) = target {
                    let id = self.frame.nodes[idx].id;
                    let offset = self.state.node_ref(id).map_or(0.0, |s| s.scroll);
                    self.scroll_to(idx, offset - delta_y, true);
                }
            }
            Top::Palette | Top::Popup => {}
        }
    }
}

/// Coarse classification of widget kinds used by routing dispatch.
#[derive(Clone, Copy, PartialEq, Eq)]
enum KindTag {
    Button,
    IconButton,
    Checkbox,
    Toggle,
    RadioGroup,
    Tabs,
    Swatch,
    TextInput,
    NumericInput,
    Dropdown,
    Slider,
    MenuButton,
    Splitter,
    VirtualList,
    ScrollArea,
    Other,
}

fn kind_tag(kind: &NodeKind) -> KindTag {
    match kind {
        NodeKind::Button { .. } => KindTag::Button,
        NodeKind::IconButton { .. } => KindTag::IconButton,
        NodeKind::Checkbox { .. } => KindTag::Checkbox,
        NodeKind::Toggle { .. } => KindTag::Toggle,
        NodeKind::RadioGroup { .. } => KindTag::RadioGroup,
        NodeKind::Tabs { .. } => KindTag::Tabs,
        NodeKind::Swatch { .. } => KindTag::Swatch,
        NodeKind::TextInput { .. } => KindTag::TextInput,
        NodeKind::NumericInput { .. } => KindTag::NumericInput,
        NodeKind::Dropdown { .. } => KindTag::Dropdown,
        NodeKind::Slider { .. } => KindTag::Slider,
        NodeKind::MenuButton { .. } => KindTag::MenuButton,
        NodeKind::Split(_) => KindTag::Splitter,
        NodeKind::VirtualList(_) => KindTag::VirtualList,
        NodeKind::ScrollArea(_) => KindTag::ScrollArea,
        _ => KindTag::Other,
    }
}

fn state_dismissed(state: &UiState, id: Id) -> bool {
    state.node_ref(id).is_some_and(|node| node.toast.dismissed)
}

/// Returns the realized virtual-row node under `(x, y)` for a list, if any.
fn row_node_at(frame: &FrameData, list_idx: usize, x: f32, y: f32) -> Option<usize> {
    let (row_h, rows, rect) = match &frame.nodes[list_idx].kind {
        NodeKind::VirtualList(data) => (
            data.row_height,
            data.rows.clone(),
            frame.nodes[list_idx].rect,
        ),
        _ => return None,
    };
    if !rect.contains(x, y) {
        return None;
    }
    let _ = row_h;
    rows.into_iter()
        .find(|entry| frame.nodes[entry.node].rect.contains(x, y))
        .map(|entry| entry.node)
}
impl Route<'_, '_> {
    // ----- focus management -------------------------------------------------------------

    fn set_focus(&mut self, new_focus: Option<Id>, keyboard: bool) {
        let old = self.state.focus;
        if old == new_focus {
            if keyboard && new_focus.is_some() {
                self.state.focus_visible = true;
            }
            return;
        }
        if let Some(old_id) = old {
            self.blur_widget(old_id);
        }
        self.state.focus = new_focus;
        self.state.focus_visible = keyboard && new_focus.is_some();
        if let Some(new_id) = new_focus {
            self.focus_widget(new_id);
        }
    }

    fn blur_widget(&mut self, id: Id) {
        let is_numeric = self
            .frame
            .nodes
            .iter()
            .find(|node| node.id == id)
            .is_some_and(|node| matches!(node.kind, NodeKind::NumericInput { .. }));
        if is_numeric {
            let (min, max, decimals) = self
                .frame
                .nodes
                .iter()
                .find(|node| node.id == id)
                .and_then(|node| match &node.kind {
                    NodeKind::NumericInput {
                        min, max, decimals, ..
                    } => Some((*min, *max, *decimals)),
                    _ => None,
                })
                .unwrap_or((0.0, 1.0, 2));
            let editing = self
                .state
                .node_ref(id)
                .and_then(|state| state.numeric.as_ref())
                .is_some_and(|numeric| numeric.editing);
            if editing {
                let buffer_text = self
                    .state
                    .node_ref(id)
                    .and_then(|state| state.text.as_ref())
                    .map(|buffer| buffer.text.clone());
                let old = self
                    .state
                    .node_ref(id)
                    .and_then(|state| state.numeric.as_ref())
                    .map_or(0.0, |numeric| numeric.value);
                let parsed = buffer_text
                    .as_deref()
                    .and_then(|text| text.trim().parse::<f64>().ok())
                    .filter(|value| value.is_finite());
                let committed = parsed.map_or(old, |value| value.clamp(min, max));
                if (committed - old).abs() > 1e-12 {
                    if let Some(numeric) = self.state.node(id).numeric.as_mut() {
                        numeric.value = committed;
                    }
                    self.actions.push(UiAction::NumericChanged {
                        id,
                        value: committed,
                    });
                }
                let node_state = self.state.node(id);
                if let Some(numeric) = node_state.numeric.as_mut() {
                    numeric.editing = false;
                }
                if let Some(buffer) = node_state.text.as_mut() {
                    buffer.set_text(&format_number(committed, decimals));
                }
            }
        }
        if let Some(buffer) = self.state.node(id).text.as_mut() {
            buffer.focus_text = None;
        }
    }

    fn focus_widget(&mut self, id: Id) {
        let Some(node) = self.frame.nodes.iter().find(|node| node.id == id) else {
            return;
        };
        match &node.kind {
            NodeKind::TextInput { .. } => {
                if let Some(buffer) = self.state.node(id).text.as_mut() {
                    buffer.begin_focus();
                    buffer.last_edit_ms = self.now_ms;
                }
            }
            NodeKind::NumericInput { decimals, .. } => {
                let decimals = *decimals;
                let value = {
                    let node_state = self.state.node(id);
                    let numeric = node_state.numeric.get_or_insert_with(Default::default);
                    numeric.editing = true;
                    numeric.focus_value = numeric.value;
                    numeric.value
                };
                if let Some(buffer) = self.state.node(id).text.as_mut() {
                    buffer.set_text(&format_number(value, decimals));
                    buffer.select_all();
                    buffer.begin_focus();
                    buffer.last_edit_ms = self.now_ms;
                }
            }
            _ => {}
        }
    }
}
