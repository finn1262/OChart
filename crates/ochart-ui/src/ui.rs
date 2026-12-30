//! Persistent UI toolkit host: [`Ui`], [`FrameInput`] and [`UiOutput`].
//!
//! The application owns one [`Ui`] for the lifetime of the window and calls
//! [`Ui::frame`] once per frame with the window bounds, input events and clipboard. Inside the
//! closure it declares widgets on the [`UiFrame`] builder; after the closure returns the toolkit
//! has routed input, updated persistent widget state and produced a physical-pixel display
//! list, the semantics tree and the list of user actions.

use std::fmt;

use ochart_platform::{Clipboard, InputEvent};
use ochart_render::{
    Color, DisplayList, Rect, Renderer, RgbaImage, TextRasterizer as RenderTextRasterizer,
};
use ochart_text::TextRasterizer;

use crate::action::UiAction;
use crate::builder::{CFrame, CKind, UiFrame};
use crate::command::{CommandRegistry, CommandSpec};
use crate::geom::{Insets, LRect};
use crate::id::Id;
use crate::paint::paint;
use crate::routing::route;
use crate::semantics::SemanticsNode;
use crate::state::{PopupKind, PopupState, TextBuffer, UiConfig, UiState};
use crate::theme::{Theme, ThemeKind};

/// Inputs for one frame.
///
/// `bounds` is the client area in **physical pixels** (the same coordinate space as mouse
/// coordinates in [`InputEvent`]); the toolkit divides by `dpi_scale` and lays everything out in
/// logical device-independent pixels, then scales the display list and semantics bounds back to
/// physical pixels. `text` is the text rasterizer used to measure text during layout — pass the
/// same backend that paints the frame (for example `BitmapTextRasterizer` or
/// `DirectWriteRasterizer`) so layout and glyphs agree.
pub struct FrameInput<'a> {
    /// Client area in physical pixels (origin is normally `0, 0`).
    pub bounds: Rect,
    /// Events since the previous frame, in order.
    pub events: &'a [InputEvent],
    /// System clipboard used by text inputs and the command palette.
    pub clipboard: &'a mut dyn Clipboard,
    /// Monotonic frame time in milliseconds (caret blink, tooltips, toasts, spinners).
    pub time_ms: i64,
    /// DPI scale factor (`1.0` = 96 DPI, `1.5` = 150%).
    pub dpi_scale: f32,
    /// Text rasterizer used for measurement during layout.
    pub text: &'a mut dyn TextRasterizer,
}

impl fmt::Debug for FrameInput<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FrameInput")
            .field("bounds", &self.bounds)
            .field("events", &self.events.len())
            .field("time_ms", &self.time_ms)
            .field("dpi_scale", &self.dpi_scale)
            .finish_non_exhaustive()
    }
}

/// Outputs of one frame.
pub struct UiOutput {
    /// Physical-pixel display list to render with [`ochart_render::Renderer::build_frame`].
    pub display_list: DisplayList,
    /// Semantics tree root (a single `Window` node whose children are the UI).
    pub semantics: Vec<SemanticsNode>,
    /// User actions in the order they occurred.
    pub actions: Vec<UiAction>,
    /// Suggested clear colour (the theme's `bg.canvas`).
    pub clear: Color,
    /// Client area size in physical pixels.
    pub size: (u32, u32),
    /// Id of the focused widget after routing, if any.
    pub focused: Option<Id>,
    /// Whether the command palette is open after routing.
    pub palette_open: bool,
    /// Whether a dropdown or menu popup was open for this frame's input routing. The popup
    /// may have closed while handling the frame's events (option click, Escape, click-away).
    pub popup_open: bool,
    /// Id of the active modal dialog after routing, if any.
    pub active_modal: Option<Id>,
}

impl fmt::Debug for UiOutput {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UiOutput")
            .field("display_items", &self.display_list.len())
            .field(
                "semantics_nodes",
                &self.semantics.first().map_or(0, SemanticsNode::node_count),
            )
            .field("actions", &self.actions)
            .field("size", &self.size)
            .field("focused", &self.focused)
            .field("palette_open", &self.palette_open)
            .field("active_modal", &self.active_modal)
            .finish()
    }
}

impl UiOutput {
    /// The root semantics node.
    pub fn semantics_root(&self) -> Option<&SemanticsNode> {
        self.semantics.first()
    }

    /// Depth-first search for a semantics node by id.
    pub fn find(&self, id: Id) -> Option<&SemanticsNode> {
        self.semantics.first().and_then(|root| root.find(id))
    }

    /// True when an action matching `predicate` was emitted this frame.
    pub fn has_action(&self, predicate: impl Fn(&UiAction) -> bool) -> bool {
        self.actions.iter().any(predicate)
    }
}

/// Persistent UI toolkit host.
///
/// Keeps the theme, command registry and widget state (focus, text edit buffers, scroll
/// offsets, selections, popup/modal/palette state) across frames.
pub struct Ui {
    state: UiState,
    config: UiConfig,
}

impl Default for Ui {
    fn default() -> Self {
        Self::new()
    }
}

fn safe_scale(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        1.0
    }
}

impl Ui {
    /// Creates a toolkit with the dark theme and no commands.
    pub fn new() -> Self {
        Self {
            state: UiState::default(),
            config: UiConfig::default(),
        }
    }

    /// Creates a toolkit with a specific theme.
    pub fn with_theme(theme: Theme) -> Self {
        let mut ui = Self::new();
        ui.config.theme = theme;
        ui
    }

    /// Current theme.
    pub fn theme(&self) -> &Theme {
        &self.config.theme
    }

    /// Replaces the theme (takes effect on the next frame; the renderer's text cache must be
    /// cleared only if the font families or DPI change, not for colour swaps).
    pub fn set_theme(&mut self, theme: Theme) {
        self.config.theme = theme;
    }

    /// Switches to a built-in theme.
    pub fn set_theme_kind(&mut self, kind: ThemeKind) {
        self.config.theme = Theme::for_kind(kind);
    }

    /// Whether motion is reduced (spinners become static).
    pub fn reduced_motion(&self) -> bool {
        self.config.reduced_motion
    }

    /// Enables or disables reduced motion.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.config.reduced_motion = reduced;
    }

    /// Current text scale factor (Windows text scaling, 1.0 = 100%).
    pub fn text_scale(&self) -> f32 {
        self.config.text_scale
    }

    /// Sets the text scale factor (clamped to `0.5..=4.0` on use).
    pub fn set_text_scale(&mut self, scale: f32) {
        if scale.is_finite() && scale > 0.0 {
            self.config.text_scale = scale.clamp(0.5, 4.0);
        }
    }

    /// The command registry.
    pub fn commands(&self) -> &CommandRegistry {
        &self.config.commands
    }

    /// Mutable access to the command registry.
    pub fn commands_mut(&mut self) -> &mut CommandRegistry {
        &mut self.config.commands
    }

    /// Registers (or replaces) a command.
    pub fn register_command(&mut self, spec: CommandSpec) {
        self.config.commands.register(spec);
    }

    /// Enables or disables a registered command.
    pub fn set_command_enabled(&mut self, id: &str, enabled: bool) {
        self.config.commands.set_enabled(id, enabled);
    }

    /// Canonical shortcut label for a command, if registered with a shortcut.
    pub fn shortcut_for(&self, id: &str) -> Option<String> {
        self.config.commands.shortcut_for(id)
    }

    /// Runs one frame: builds and lays out widgets with `build`, routes `input.events`, updates
    /// persistent state and returns the display list, semantics tree and actions.
    ///
    /// ```ignore
    /// let out = ui.frame(
    ///     FrameInput { bounds, events: &events, clipboard: &mut clipboard, time_ms, dpi_scale, text: &mut rasterizer },
    ///     |ui| {
    ///         ui.panel(id("main"), |ui| {
    ///             ui.label("Hello");
    ///             ui.button(id("save"), "Save");
    ///         });
    ///     },
    /// );
    /// if ui.clicked(id("save")) { /* handle */ }
    /// ```
    pub fn frame<'a>(
        &'a mut self,
        input: FrameInput<'a>,
        build: impl FnOnce(&mut UiFrame<'_>),
    ) -> UiOutput {
        let FrameInput {
            bounds,
            events,
            clipboard,
            time_ms,
            dpi_scale,
            text,
        } = input;
        let dpi = safe_scale(dpi_scale);
        let origin_x = if bounds.x.is_finite() { bounds.x } else { 0.0 };
        let origin_y = if bounds.y.is_finite() { bounds.y } else { 0.0 };
        let logical_w = (if bounds.w.is_finite() {
            bounds.w.max(0.0)
        } else {
            0.0
        }) / dpi;
        let logical_h = (if bounds.h.is_finite() {
            bounds.h.max(0.0)
        } else {
            0.0
        }) / dpi;
        let logical_bounds = LRect::new(origin_x / dpi, origin_y / dpi, logical_w, logical_h);
        let text_scale = if self.config.text_scale.is_finite() {
            self.config.text_scale.clamp(0.5, 4.0)
        } else {
            1.0
        };
        self.state.frame += 1;

        let Ui { state, config } = self;
        let mut tree = crate::tree::FrameData::new(logical_bounds, dpi, text_scale, time_ms);
        {
            let mut frame_ui = UiFrame::new(&mut tree, &mut *state, &config.theme, text);
            frame_ui.stack.push(CFrame {
                node: 0,
                kind: CKind::Stack,
                attached: false,
                origin_x: logical_bounds.x,
                origin_y: logical_bounds.y,
                content_w: logical_w,
                pad: Insets::ZERO,
                gap: 0.0,
                fixed_h: Some(logical_h),
                fill_h: logical_h,
                used_main: 0.0,
                has_child: false,
                max_child_h: 0.0,
                spacers: Vec::new(),
                grid_cols: 1,
                grid_col: 0,
                grid_row_max_h: 0.0,
                center_x: false,
                align_center: false,
            });
            build(&mut frame_ui);
            frame_ui.finish_frame();
        }

        let mut actions: Vec<UiAction> = Vec::new();
        let popup_open = state.popup.is_some();
        route(
            &mut tree,
            &mut *state,
            &config.commands,
            &config.theme,
            text,
            clipboard,
            events,
            &mut actions,
        );
        let painted = paint(
            &tree,
            &mut *state,
            &config.theme,
            &config.commands,
            text,
            config.reduced_motion,
        );
        state.last_actions = actions.clone();
        let active_modal = tree
            .modals
            .iter()
            .rev()
            .map(|&idx| tree.nodes[idx].id)
            .find(|id| state.dismissed_modal != Some((state.frame, *id)));
        UiOutput {
            display_list: painted.display_list,
            semantics: painted.semantics,
            actions,
            clear: painted.clear,
            size: (
                if bounds.w.is_finite() {
                    bounds.w.max(0.0) as u32
                } else {
                    0
                },
                if bounds.h.is_finite() {
                    bounds.h.max(0.0) as u32
                } else {
                    0
                },
            ),
            focused: state.focus,
            palette_open: state.palette_open,
            popup_open,
            active_modal,
        }
    }

    // ----- post-frame queries -----------------------------------------------------------

    /// True when `id` was clicked this frame (button, icon button, menu item, empty-state action).
    pub fn clicked(&self, id: Id) -> bool {
        self.state
            .last_actions
            .iter()
            .any(|action| matches!(action, UiAction::Clicked(item) if *item == id))
    }

    /// True when the text of `id` changed this frame.
    pub fn changed(&self, id: Id) -> bool {
        self.state
            .last_actions
            .iter()
            .any(|action| matches!(action, UiAction::TextChanged { id: item, .. } if *item == id))
    }

    /// Actions emitted during the last frame.
    pub fn last_actions(&self) -> &[UiAction] {
        &self.state.last_actions
    }

    /// Current text of a text or numeric input.
    pub fn text_value(&self, id: Id) -> Option<&str> {
        self.state
            .nodes
            .get(&id)
            .and_then(|node| node.text.as_ref())
            .map(|buffer| buffer.text.as_str())
    }

    /// Overwrites the buffer of a text or numeric input (application sync). A no-op when the
    /// buffer already holds `text`; otherwise the caret moves to the end and undo history clears.
    pub fn set_text(&mut self, id: Id, text: &str) {
        let state = self.state.nodes.entry(id).or_default();
        let buffer = state.text.get_or_insert_with(TextBuffer::new);
        if buffer.text != text {
            buffer.set_text(text);
        }
    }

    /// Selects all text in an input buffer so typing replaces the current value.
    pub fn select_text_all(&mut self, id: Id) {
        if let Some(buffer) = self.state.nodes.entry(id).or_default().text.as_mut() {
            buffer.select_all();
        }
    }

    /// Initialises a text input buffer only when it does not exist yet.
    pub fn ensure_text(&mut self, id: Id, text: &str) {
        let state = self.state.nodes.entry(id).or_default();
        if state.text.is_none() {
            state.text = Some(TextBuffer::with_text(text));
        }
    }

    /// Current vertical scroll offset of a scroll area or virtual list.
    pub fn scroll_offset(&self, id: Id) -> Option<f32> {
        self.state
            .nodes
            .get(&id)
            .filter(|node| node.scroll_initialized)
            .map(|node| node.scroll)
    }

    /// Sets the scroll offset of a scroll area or virtual list; clamped on the next frame.
    pub fn set_scroll_offset(&mut self, id: Id, offset: f32) {
        let state = self.state.node(id);
        state.scroll = if offset.is_finite() {
            offset.max(0.0)
        } else {
            0.0
        };
        state.scroll_initialized = true;
    }

    /// Effective logical size of the first pane of a splitter.
    pub fn splitter_size(&self, id: Id) -> Option<f32> {
        self.state
            .nodes
            .get(&id)
            .and_then(|node| node.split.as_ref())
            .map(|split| split.size)
    }

    /// Effective value of a slider.
    pub fn slider_value(&self, id: Id) -> Option<f32> {
        self.state
            .nodes
            .get(&id)
            .and_then(|node| node.slider.as_ref())
            .map(|slider| slider.value)
    }

    /// Effective value of a numeric input.
    pub fn numeric_value(&self, id: Id) -> Option<f64> {
        self.state
            .nodes
            .get(&id)
            .and_then(|node| node.numeric.as_ref())
            .map(|numeric| numeric.value)
    }

    /// Effective selection of a virtual list.
    pub fn list_selected(&self, id: Id) -> Option<usize> {
        self.state
            .nodes
            .get(&id)
            .and_then(|node| node.list.as_ref())
            .and_then(|list| list.selected)
    }

    /// Currently focused widget id.
    pub fn focused(&self) -> Option<Id> {
        self.state.focus
    }

    /// True when focus arrived through the keyboard and widgets draw the focus ring.
    pub fn focus_visible(&self) -> bool {
        self.state.focus_visible
    }

    /// Clears keyboard focus (for example when the chart canvas is clicked or right-clicked),
    /// so single-key command shortcuts fire again on the next frame.
    pub fn clear_focus(&mut self) {
        self.state.focus = None;
        self.state.focus_visible = false;
    }

    /// True while the command palette is open.
    pub fn palette_open(&self) -> bool {
        self.state.palette_open
    }

    /// Opens the command palette (equivalent to pressing Ctrl+K).
    pub fn open_command_palette(&mut self) {
        if !self.state.palette_open {
            self.state.palette_open = true;
            self.state.palette_restore_focus = self.state.focus;
            self.state.palette = TextBuffer::new();
            self.state.palette_selected = 0;
            self.state.focus_visible = true;
            self.state.tooltip_suppressed = true;
        }
    }

    /// Closes the command palette and restores the previously focused widget.
    pub fn close_command_palette(&mut self) {
        self.state.palette_open = false;
        self.state.palette_restore_focus = None;
    }

    /// Opens the context menu `id` at logical coordinates `(x, y)`. The menu is declared during
    /// the frame with [`UiFrame::context_menu`].
    pub fn open_context_menu(&mut self, id: Id, x: f32, y: f32) {
        let state = self.state.node(id);
        state.menu_pos = Some((x, y));
        self.state.popup = Some(PopupState {
            owner: id,
            kind: PopupKind::Menu,
            highlight: 0,
        });
    }

    /// Closes any open dropdown or menu popup.
    pub fn close_popup(&mut self) {
        self.state.popup = None;
    }

    /// Renders `output` with `renderer` and `text` into an RGBA image (helper for tests,
    /// exports and headless goldens).
    pub fn render_golden(
        output: &UiOutput,
        renderer: &mut Renderer,
        text: &mut dyn RenderTextRasterizer,
    ) -> RgbaImage {
        let (width, height) = output.size;
        let frame = renderer.build_frame(&output.display_list, width, height, output.clear, text);
        ochart_render::rasterize(&frame, width, height)
    }
}
