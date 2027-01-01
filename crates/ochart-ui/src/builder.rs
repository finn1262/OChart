//! Declarative element builder and eager logical layout pass ([`UiFrame`]).
//!
//! Applications call widget methods on [`UiFrame`] inside the closure passed to
//! [`Ui::frame`](crate::Ui::frame). Each call measures text with the frame's text rasterizer,
//! allocates space from the enclosing container in logical pixels, creates a node in the
//! per-frame tree and, for containers, runs the child closure. All layout happens during this
//! build pass; input routing and painting run afterwards on the finished tree.

use ochart_render::Color;
use ochart_text::{TextAlign as TextTextAlign, TextRasterizer, TextStyle, layout_text_ellipsized};

use crate::geom::{Insets, LRect};
use crate::id::Id;
use crate::options::{
    DropdownOptions, EmptyStateOptions, MenuItemOptions, ModalOptions, NumericInputOptions,
    SliderOptions, TextInputOptions, ToastOptions, VirtualListConfig,
};
use crate::painter::{BuiltinIcon, Painter, paint_icon};
use crate::state::{ListState, NumericState, SliderState, SplitState, TextBuffer, UiState};
use crate::theme::{Theme, TypeToken};
use crate::tree::{
    ButtonVariant, FrameStyle, Layer, ModalData, Node, NodeKind, Orientation, RowEntry, ScrollData,
    SplitData, VirtualListData, build_popup_info, intersect_subtree_clip, menu_item_width,
    set_subtree_layer, translate_nodes,
};

/// Restores a scrolled subtree's inherited clip before intersecting it with the fixed scroll
/// viewport (`viewport`). `offset` is the positive scroll distance applied to the subtree.
fn restore_scroll_clips(nodes: &mut [Node], index: usize, viewport: LRect, offset: f32) {
    if let Some(child_clip) = nodes[index].clip {
        let restored = child_clip.translated(0.0, offset);
        nodes[index].clip = restored.intersect(&viewport);
    }
    for child in nodes[index].children.clone() {
        restore_scroll_clips(nodes, child, viewport, offset);
    }
}

/// Width/height request of a widget inside its parent container.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SizeReq {
    /// Hug the natural size, clamped to the available space.
    Auto,
    /// Fill the available space (main-axis remainder for rows).
    Fill,
    /// Fixed logical pixels, clamped to the available space.
    Fixed(f32),
}

/// Container layout algorithm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CKind {
    Column,
    Row,
    Stack,
    Grid,
    Scroll,
    ModalBody,
}

/// Open container layout frame on the builder stack.
pub(crate) struct CFrame {
    pub node: usize,
    pub kind: CKind,
    pub attached: bool,
    pub origin_x: f32,
    pub origin_y: f32,
    pub content_w: f32,
    pub pad: Insets,
    pub gap: f32,
    pub fixed_h: Option<f32>,
    pub fill_h: f32,
    pub used_main: f32,
    pub has_child: bool,
    pub max_child_h: f32,
    pub spacers: Vec<usize>,
    pub grid_cols: usize,
    pub grid_col: usize,
    pub grid_row_max_h: f32,
    pub center_x: bool,
    pub align_center: bool,
}

struct SlotBase {
    x: f32,
    y: f32,
    w: f32,
    remaining_fill: f32,
}

fn compute_slot(frame: &CFrame, wreq: SizeReq, natural_w: f32) -> SlotBase {
    let gap = frame.gap;
    let (x_base, y, avail_w, remaining_fill) = match frame.kind {
        CKind::Column | CKind::ModalBody => (
            frame.origin_x,
            frame.origin_y + frame.used_main,
            frame.content_w,
            (frame.fixed_h.unwrap_or(frame.fill_h) - frame.used_main).max(0.0),
        ),
        CKind::Row => {
            let remaining_w = (frame.content_w - frame.used_main).max(0.0);
            (
                frame.origin_x + frame.used_main,
                frame.origin_y,
                remaining_w,
                frame.fill_h.max(0.0),
            )
        }
        CKind::Stack => (
            frame.origin_x,
            frame.origin_y,
            frame.content_w,
            frame.fixed_h.unwrap_or(frame.fill_h).max(0.0),
        ),
        CKind::Grid => {
            let cols = frame.grid_cols.max(1);
            let cell_w = ((frame.content_w - gap * ((cols - 1) as f32)) / (cols as f32)).max(0.0);
            let x = frame.origin_x + (frame.grid_col as f32) * (cell_w + gap);
            let y = frame.origin_y + frame.used_main;
            let rem_h = (frame.fixed_h.unwrap_or(frame.fill_h) - frame.used_main).max(0.0);
            (x, y, cell_w, rem_h)
        }
        CKind::Scroll => (
            frame.origin_x,
            frame.origin_y + frame.used_main,
            frame.content_w,
            frame.fill_h.max(0.0),
        ),
    };
    let avail_w = avail_w.max(0.0);
    let w = match wreq {
        SizeReq::Fill => avail_w,
        SizeReq::Fixed(v) => v.max(0.0).min(avail_w),
        SizeReq::Auto => natural_w.max(0.0).min(avail_w),
    };
    let centered = frame.center_x && matches!(frame.kind, CKind::Column | CKind::ModalBody);
    let x = if centered {
        x_base + ((avail_w - w) * 0.5).max(0.0)
    } else {
        x_base
    };
    SlotBase {
        x,
        y,
        w,
        remaining_fill,
    }
}

fn advance_cursor(frame: &mut CFrame, w: f32, h: f32) {
    match frame.kind {
        CKind::Column | CKind::ModalBody | CKind::Scroll => {
            frame.used_main += h + frame.gap;
            frame.has_child = true;
        }
        CKind::Row => {
            frame.used_main += w + frame.gap;
            frame.max_child_h = frame.max_child_h.max(h);
            frame.has_child = true;
        }
        CKind::Stack => {
            frame.has_child = true;
        }
        CKind::Grid => {
            frame.grid_row_max_h = frame.grid_row_max_h.max(h);
            frame.has_child = true;
            frame.grid_col += 1;
            if frame.grid_col >= frame.grid_cols.max(1) {
                frame.used_main += frame.grid_row_max_h + frame.gap;
                frame.grid_col = 0;
                frame.grid_row_max_h = 0.0;
            }
        }
    }
}

fn is_flex_spacer(nodes: &[Node], index: usize, spacers: &[usize]) -> bool {
    spacers.contains(&index) && matches!(nodes[index].kind, NodeKind::Spacer { flex: true })
}

fn finalize_row(frame: &CFrame, nodes: &mut [Node], spacers: &[usize]) -> f32 {
    let children = nodes[frame.node].children.clone();
    let n = children.len();
    let mut fixed_w = 0.0_f32;
    for &child in &children {
        if !is_flex_spacer(nodes, child, spacers) {
            fixed_w += nodes[child].rect.w;
        }
    }
    let total_gaps = if n > 1 {
        frame.gap * ((n - 1) as f32)
    } else {
        0.0
    };
    let remaining = (frame.content_w - fixed_w - total_gaps).max(0.0);
    let share = if spacers.is_empty() {
        0.0
    } else {
        remaining / (spacers.len() as f32)
    };
    let mut cursor = 0.0_f32;
    for &child in &children {
        if is_flex_spacer(nodes, child, spacers) {
            let final_x = frame.origin_x + cursor;
            let node = &mut nodes[child];
            node.rect.x = final_x;
            node.rect.w = share;
            node.rect.y = frame.origin_y;
            node.hit = node.rect;
            cursor += share + frame.gap;
        } else {
            let final_x = frame.origin_x + cursor;
            let dx = final_x - nodes[child].rect.x;
            translate_nodes(nodes, child, dx, 0.0);
            cursor += nodes[child].rect.w + frame.gap;
        }
    }
    let mut max_h = 0.0_f32;
    for &child in &children {
        if !is_flex_spacer(nodes, child, spacers) {
            max_h = max_h.max(nodes[child].rect.h);
        }
    }
    let content_h = frame.fixed_h.unwrap_or(max_h);
    if frame.align_center {
        for &child in &children {
            let h = nodes[child].rect.h;
            let dy = ((content_h - h) * 0.5).max(0.0);
            if dy > 0.0 {
                translate_nodes(nodes, child, 0.0, dy);
            }
        }
    }
    for &child in &children {
        if is_flex_spacer(nodes, child, spacers) {
            let node = &mut nodes[child];
            node.rect.y = frame.origin_y;
            node.rect.h = content_h;
            node.hit = node.rect;
        }
    }
    content_h
}

/// Per-frame widget builder passed to the [`Ui::frame`](crate::Ui::frame) closure.
///
/// Every method lays out one element immediately (in logical pixels) using the enclosing
/// container. Widget methods return `()`: input is routed after the closure finishes and the
/// resulting actions and effective values are collected in
/// [`UiOutput`](crate::UiOutput) and read back from [`Ui`](crate::Ui).
pub struct UiFrame<'a> {
    pub(crate) tree: &'a mut crate::tree::FrameData,
    pub(crate) state: &'a mut UiState,
    pub(crate) theme: &'a Theme,
    pub(crate) text: &'a mut dyn TextRasterizer,
    pub(crate) stack: Vec<CFrame>,
    pub(crate) scope: Vec<Id>,
    pub(crate) disabled_depth: usize,
    pub(crate) auto_seq: usize,
    pub(crate) tooltip_seq: usize,
    pub(crate) menu_owners: Vec<usize>,
}

const TOKEN_KEYS: [u8; 9] = [0, 1, 2, 3, 4, 5, 6, 7, 8];

fn token_key(token: TypeToken) -> u8 {
    match token {
        TypeToken::Caption => TOKEN_KEYS[0],
        TypeToken::Small => TOKEN_KEYS[1],
        TypeToken::SmallStrong => TOKEN_KEYS[2],
        TypeToken::Body => TOKEN_KEYS[3],
        TypeToken::BodyStrong => TOKEN_KEYS[4],
        TypeToken::TitleSm => TOKEN_KEYS[5],
        TypeToken::Title => TOKEN_KEYS[6],
        TypeToken::Heading => TOKEN_KEYS[7],
        TypeToken::Mono => TOKEN_KEYS[8],
    }
}

/// Formats a float with a fixed number of decimals, normalising `-0`.
pub(crate) fn format_number(value: f64, decimals: usize) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    let decimals = decimals.min(12);
    format!("{value:.decimals$}")
}

/// Formats a slider value compactly (up to two decimals, trailing zeros trimmed).
pub(crate) fn format_compact(value: f32) -> String {
    let text = format!("{:.2}", if value == 0.0 { 0.0 } else { value });
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-" {
        String::from("0")
    } else {
        trimmed.to_owned()
    }
}

impl<'a> UiFrame<'a> {
    pub(crate) fn new(
        tree: &'a mut crate::tree::FrameData,
        state: &'a mut UiState,
        theme: &'a Theme,
        text: &'a mut dyn TextRasterizer,
    ) -> Self {
        Self {
            tree,
            state,
            theme,
            text,
            stack: Vec::new(),
            scope: Vec::new(),
            disabled_depth: 0,
            auto_seq: 0,
            tooltip_seq: 0,
            menu_owners: Vec::new(),
        }
    }

    // ----- text measurement helpers -----------------------------------------------------

    /// The active theme (colours, spacing, radii) for custom painting.
    pub fn theme(&self) -> &Theme {
        self.theme
    }

    fn font_style(&self, token: TypeToken) -> TextStyle {
        self.theme
            .text_style(token, self.tree.dpi, self.tree.text_scale)
    }

    /// Measures a single line with the frame's rasterizer; returns logical `(width, line
    /// height)`.
    pub(crate) fn measure(&mut self, text: &str, token: TypeToken) -> (f32, f32) {
        let key = (token_key(token), text.to_owned());
        if let Some(cached) = self.tree.cache.get(&key) {
            return *cached;
        }
        let style = self.font_style(token);
        let metrics = self.text.measure_line(text, &style);
        let dpi = safe_dpi(self.tree.dpi);
        let width = metrics.width / dpi;
        let line_h = metrics.line_height.max(metrics.height).max(1.0) / dpi;
        let value = (width.max(0.0), line_h);
        self.tree.cache.insert(key, value);
        value
    }

    fn natural_line_width(&mut self, text: &str, token: TypeToken) -> f32 {
        let mut width = 0.0_f32;
        for line in text.split('\n') {
            let (line_w, _) = self.measure(line, token);
            width = width.max(line_w);
        }
        width
    }

    /// Lays text out with [`ochart_text::layout_text`] (or the ellipsized variant) at `width`
    /// logical pixels and returns the block height in logical pixels.
    pub(crate) fn block_height(
        &mut self,
        text: &str,
        token: TypeToken,
        width: f32,
        wrap: bool,
        ellipsis: bool,
    ) -> f32 {
        let style = self.font_style(token);
        let dpi = safe_dpi(self.tree.dpi);
        let max_w_px = width.max(0.0) * dpi;
        let layout = layout_text_ellipsized(
            self.text,
            text,
            &style,
            Some(max_w_px),
            wrap && !ellipsis,
            TextTextAlign::Left,
            ellipsis && !wrap,
        );
        let height = layout.height / dpi;
        if height > 0.0 {
            height
        } else {
            self.theme.line_height(token, self.tree.text_scale)
        }
    }

    // ----- ids & scopes -----------------------------------------------------------------

    /// Explicit widget ids are used exactly as passed by the application. Built-in composite
    /// widgets (virtual list rows, semantic children) derive child ids explicitly from their
    /// own id; automatic ids for unlabelled elements derive from the enclosing container scope.
    pub(crate) fn scoped(&self, local: Id) -> Id {
        local
    }

    fn auto_id(&mut self, prefix: &str) -> Id {
        let seq = self.auto_seq;
        self.auto_seq += 1;
        let local = Id::new(&format!("{prefix}#{seq}"));
        match self.scope.last() {
            Some(parent) => parent.derive(local),
            None => local,
        }
    }

    fn is_disabled(&self) -> bool {
        self.disabled_depth > 0
    }

    // ----- node allocation --------------------------------------------------------------

    fn alloc_leaf(
        &mut self,
        wreq: SizeReq,
        hreq: SizeReq,
        natural_w: f32,
        intrinsic_h: impl FnOnce(f32) -> f32,
    ) -> LRect {
        let Some(index) = self.stack.len().checked_sub(1) else {
            return LRect::new(0.0, 0.0, 0.0, 0.0);
        };
        let frame = &mut self.stack[index];
        let slot = compute_slot(frame, wreq, natural_w);
        let h = match hreq {
            SizeReq::Fill => slot.remaining_fill.max(0.0),
            SizeReq::Fixed(v) => v.max(0.0),
            SizeReq::Auto => intrinsic_h(slot.w).max(0.0),
        };
        let rect = LRect::new(slot.x, slot.y, slot.w, h);
        advance_cursor(frame, slot.w, h);
        rect
    }

    fn attach_leaf(&mut self, mut node: Node) -> usize {
        node.disabled = node.disabled || self.is_disabled();
        if let Some(frame) = self.stack.last() {
            let parent_idx = frame.node;
            let parent_clip = self.tree.nodes[parent_idx].clip;
            if node.clip.is_none() {
                node.clip = parent_clip;
            }
            node.parent = Some(parent_idx);
            let idx = self.tree.add_node(node);
            self.tree.nodes[parent_idx].children.push(idx);
            idx
        } else {
            self.tree.add_node(node)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn open_container_impl(
        &mut self,
        id: Id,
        kind: NodeKind,
        ckind: CKind,
        wreq: SizeReq,
        hreq: SizeReq,
        natural_w: f32,
        gap: f32,
        pad: Insets,
        center_x: bool,
        align_center: bool,
    ) -> usize {
        let Some(index) = self.stack.len().checked_sub(1) else {
            return self.tree.root;
        };
        let (slot, fixed_h, fill_h) = {
            let frame = &self.stack[index];
            let slot = compute_slot(frame, wreq, natural_w);
            let (fixed_h, fill_h) = match hreq {
                SizeReq::Fill => {
                    let content_h = (slot.remaining_fill - pad.vertical()).max(0.0);
                    (Some(content_h), content_h)
                }
                SizeReq::Fixed(v) => {
                    let content_h = (v.max(0.0) - pad.vertical()).max(0.0);
                    (Some(content_h), content_h)
                }
                SizeReq::Auto => (None, (slot.remaining_fill - pad.vertical()).max(0.0)),
            };
            (slot, fixed_h, fill_h)
        };
        let content_w = (slot.w - pad.horizontal()).max(0.0);
        let outer_h = fixed_h.map_or(pad.vertical(), |h| h + pad.vertical());
        let mut node = Node::new(id, kind, LRect::new(slot.x, slot.y, slot.w, outer_h));
        node.disabled = self.is_disabled();
        let node_idx = {
            let frame = &mut self.stack[index];
            let parent_idx = frame.node;
            let parent_clip = self.tree.nodes[parent_idx].clip;
            node.clip = parent_clip;
            node.parent = Some(parent_idx);
            let _ = (slot.w, outer_h);
            let idx = self.tree.add_node(node);
            self.tree.nodes[parent_idx].children.push(idx);
            // The parent's cursor is advanced once in close_frame, when the real height is known.
            idx
        };
        self.stack.push(CFrame {
            node: node_idx,
            kind: ckind,
            attached: true,
            origin_x: slot.x + pad.left,
            origin_y: slot.y + pad.top,
            content_w,
            pad,
            gap,
            fixed_h,
            fill_h,
            used_main: 0.0,
            has_child: false,
            max_child_h: 0.0,
            spacers: Vec::new(),
            grid_cols: 1,
            grid_col: 0,
            grid_row_max_h: 0.0,
            center_x,
            align_center,
        });
        node_idx
    }

    fn close_frame(&mut self) -> Option<usize> {
        let frame = self.stack.pop()?;
        let content_h = match frame.kind {
            CKind::Row => finalize_row(&frame, &mut self.tree.nodes, &frame.spacers),
            CKind::Column | CKind::ModalBody => frame.fixed_h.unwrap_or(if frame.has_child {
                (frame.used_main - frame.gap).max(0.0)
            } else {
                0.0
            }),
            CKind::Grid => {
                let total = if frame.grid_col > 0 {
                    frame.used_main + frame.grid_row_max_h
                } else if frame.has_child {
                    (frame.used_main - frame.gap).max(0.0)
                } else {
                    0.0
                };
                frame.fixed_h.unwrap_or(total)
            }
            CKind::Stack | CKind::Scroll => frame.fixed_h.unwrap_or(frame.fill_h).max(0.0),
        };
        let outer_w = frame.content_w + frame.pad.horizontal();
        let outer_h = content_h + frame.pad.vertical();
        {
            let node = &mut self.tree.nodes[frame.node];
            node.rect.w = outer_w;
            node.rect.h = outer_h;
            node.hit = node.rect;
            // Auto-height column/grid content can grow taller than a scrolling parent's
            // viewport; expand the container's own clip to its full laid-out rect so its
            // children remain reachable after the scroll offset translates them.
            if matches!(frame.kind, CKind::Column | CKind::Grid)
                && let Some(clip) = node.clip
            {
                let x = clip.x.min(node.rect.x);
                let y = clip.y.min(node.rect.y);
                let right = clip.right().max(node.rect.right());
                let bottom = clip.bottom().max(node.rect.bottom());
                node.clip = Some(LRect::new(
                    x,
                    y,
                    (right - x).max(0.0),
                    (bottom - y).max(0.0),
                ));
            }
        }
        if frame.attached {
            if let Some(parent) = self.stack.last_mut() {
                advance_cursor(parent, outer_w, outer_h);
            }
        }
        Some(frame.node)
    }

    // ----- containers -------------------------------------------------------------------

    /// Stacks children vertically, filling the parent width and hugging content height.
    pub fn column(&mut self, id: impl Into<Id>, build: impl FnOnce(&mut UiFrame<'_>)) {
        self.column_gap(id, 8.0, build);
    }

    /// Column with a custom gap and auto height.
    pub fn column_gap(
        &mut self,
        id: impl Into<Id>,
        gap: f32,
        build: impl FnOnce(&mut UiFrame<'_>),
    ) {
        let local = id.into();
        let id = self.scoped(local);
        self.open_container_impl(
            id,
            NodeKind::Column,
            CKind::Column,
            SizeReq::Fill,
            SizeReq::Auto,
            0.0,
            gap,
            Insets::ZERO,
            false,
            false,
        );
        self.scope.push(id);
        build(self);
        self.scope.pop();
        self.close_frame();
    }

    /// Column that fills the available height, with a custom gap.
    pub fn column_fill(
        &mut self,
        id: impl Into<Id>,
        gap: f32,
        build: impl FnOnce(&mut UiFrame<'_>),
    ) {
        let id = self.scoped(id.into());
        self.open_container_impl(
            id,
            NodeKind::Column,
            CKind::Column,
            SizeReq::Fill,
            SizeReq::Fill,
            0.0,
            gap,
            Insets::ZERO,
            false,
            false,
        );
        self.scope.push(id);
        build(self);
        self.scope.pop();
        self.close_frame();
    }

    /// Row with the default 8 DIP gap, filling width and hugging the tallest child.
    pub fn row(&mut self, id: impl Into<Id>, build: impl FnOnce(&mut UiFrame<'_>)) {
        self.row_gap(id, 8.0, build);
    }

    /// Row with a custom gap.
    pub fn row_gap(&mut self, id: impl Into<Id>, gap: f32, build: impl FnOnce(&mut UiFrame<'_>)) {
        let id = self.scoped(id.into());
        self.open_container_impl(
            id,
            NodeKind::Row,
            CKind::Row,
            SizeReq::Fill,
            SizeReq::Auto,
            0.0,
            gap,
            Insets::ZERO,
            false,
            false,
        );
        self.scope.push(id);
        build(self);
        self.scope.pop();
        self.close_frame();
    }

    /// Row with vertically centered children and a custom gap.
    pub fn row_centered(
        &mut self,
        id: impl Into<Id>,
        gap: f32,
        build: impl FnOnce(&mut UiFrame<'_>),
    ) {
        let id = self.scoped(id.into());
        self.open_container_impl(
            id,
            NodeKind::Row,
            CKind::Row,
            SizeReq::Fill,
            SizeReq::Auto,
            0.0,
            gap,
            Insets::ZERO,
            false,
            true,
        );
        self.scope.push(id);
        build(self);
        self.scope.pop();
        self.close_frame();
    }

    /// App-shell page layout inside a fill-height column: `header` sits at the top, `footer` is
    /// pinned to the bottom (its height is measured first and reserved), and `body` fills the
    /// remaining space between them. Children are painted in header, body, footer order.
    ///
    /// Use this instead of a plain `column_fill` when a fill-height body (such as `split_h` or
    /// `scroll_area`) is followed by a bottom bar: a plain column hands all remaining height to
    /// the fill child, which would push later siblings outside the window.
    pub fn page(
        &mut self,
        id: impl Into<Id>,
        gap: f32,
        header: impl FnOnce(&mut UiFrame<'_>),
        body: impl FnOnce(&mut UiFrame<'_>),
        footer: impl FnOnce(&mut UiFrame<'_>),
    ) {
        let id = self.scoped(id.into());
        self.open_container_impl(
            id,
            NodeKind::Column,
            CKind::Column,
            SizeReq::Fill,
            SizeReq::Fill,
            0.0,
            gap,
            Insets::ZERO,
            false,
            false,
        );
        let Some(page_idx) = self.stack.last().map(|frame| frame.node) else {
            return;
        };
        let (origin_x, origin_y, content_w, content_h) = {
            let frame = self.stack.last().expect("page frame");
            (
                frame.origin_x,
                frame.origin_y,
                frame.content_w,
                frame.fixed_h.unwrap_or(frame.fill_h),
            )
        };
        let page_clip = self.tree.nodes[page_idx].clip;
        self.scope.push(id);
        header(self);
        let used_after_header = self.stack.last().map_or(0.0, |frame| frame.used_main);
        // Measure the footer first at a temporary origin so the body knows how much height is
        // left. The footer node stays a child of the page and is moved to the bottom afterwards.
        let footer_id = id.child("footer");
        let mut footer_node = Node::new(
            footer_id,
            NodeKind::Column,
            LRect::new(origin_x, origin_y, content_w, 0.0),
        );
        footer_node.interactive = false;
        footer_node.focusable = false;
        footer_node.disabled = self.is_disabled();
        footer_node.clip = page_clip;
        footer_node.parent = Some(page_idx);
        let footer_idx = self.tree.add_node(footer_node);
        self.stack.push(CFrame {
            node: footer_idx,
            kind: CKind::Column,
            attached: false,
            origin_x,
            origin_y,
            content_w,
            pad: Insets::ZERO,
            gap,
            fixed_h: None,
            fill_h: 0.0,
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
        self.scope.push(footer_id);
        footer(self);
        self.scope.pop();
        let footer_frame = self.stack.pop();
        let footer_h = footer_frame.map_or(0.0, |frame| {
            if frame.has_child {
                (frame.used_main - frame.gap).max(0.0)
            } else {
                0.0
            }
        });
        let reserved = if footer_h > 0.0 { footer_h + gap } else { 0.0 };
        let body_h = (content_h - used_after_header - reserved).max(0.0);
        // Body: fills the space between header and footer, attached to the page node.
        self.stack.push(CFrame {
            node: page_idx,
            kind: CKind::Column,
            attached: false,
            origin_x,
            origin_y: origin_y + used_after_header,
            content_w,
            pad: Insets::ZERO,
            gap,
            fixed_h: Some(body_h),
            fill_h: body_h,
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
        body(self);
        let _ = self.stack.pop();
        // Move the footer to the bottom of the page and append it after the body children.
        let footer_y = origin_y + content_h - footer_h;
        translate_nodes(&mut self.tree.nodes, footer_idx, 0.0, footer_y - origin_y);
        let footer_node = &mut self.tree.nodes[footer_idx];
        footer_node.rect = LRect::new(origin_x, footer_y, content_w, footer_h);
        footer_node.hit = footer_node.rect;
        footer_node.layer = Layer::Base;
        let page_idx = self.tree.nodes[page_idx].id;
        let _ = page_idx;
        self.tree.nodes[footer_idx].parent = self.stack.last().map(|frame| frame.node);
        if let Some(page) = self.stack.last() {
            let page_node = page.node;
            self.tree.nodes[page_node].children.push(footer_idx);
        }
        self.scope.pop();
        let popped = self.stack.pop();
        if let Some(frame) = popped {
            let outer_w = frame.content_w + frame.pad.horizontal();
            let outer_h = content_h + frame.pad.vertical();
            {
                let node = &mut self.tree.nodes[frame.node];
                node.rect.w = outer_w;
                node.rect.h = outer_h;
                node.hit = node.rect;
            }
            if frame.attached {
                if let Some(parent) = self.stack.last_mut() {
                    advance_cursor(parent, outer_w, outer_h);
                }
            }
        }
    }

    /// Overlay stack: children are placed at the stack origin. `Fill`-sized children (the
    /// default for containers such as `stack`, `column_fill`, `panel_fill`) receive the full
    /// stack area; auto-height widgets hug their content. The stack fills its parent.
    pub fn stack(&mut self, id: impl Into<Id>, build: impl FnOnce(&mut UiFrame<'_>)) {
        let id = self.scoped(id.into());
        self.open_container_impl(
            id,
            NodeKind::Stack,
            CKind::Stack,
            SizeReq::Fill,
            SizeReq::Fill,
            0.0,
            0.0,
            Insets::ZERO,
            false,
            false,
        );
        self.scope.push(id);
        build(self);
        self.scope.pop();
        self.close_frame();
    }

    /// Absolute-positioned floating row on the base layer with no layout footprint.
    ///
    /// Lays out its children left-to-right at `(x, y)` in logical pixels with a fixed
    /// `(width, height)`, painted above the regular shell content in build order. Interactive
    /// children are hit-tested like normal base-layer widgets, so clicks outside the row fall
    /// through to whatever is underneath. Used for the draggable favourite-tools strip.
    pub fn floating_row(
        &mut self,
        id: impl Into<Id>,
        style: FrameStyle,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        build: impl FnOnce(&mut UiFrame<'_>),
    ) {
        let id = self.scoped(id.into());
        let pad = style.padding;
        let gap = style.gap;
        let width = width.max(0.0);
        let height = height.max(0.0);
        let content_w = (width - pad.horizontal()).max(0.0);
        let content_h = (height - pad.vertical()).max(0.0);
        let mut node = Node::new(
            id,
            NodeKind::Frame { style },
            LRect::new(x, y, width, height),
        );
        node.disabled = self.is_disabled();
        let root = self.tree.root;
        node.parent = Some(root);
        let idx = self.tree.add_node(node);
        self.tree.nodes[root].children.push(idx);
        self.stack.push(CFrame {
            node: idx,
            kind: CKind::Row,
            attached: false,
            origin_x: x + pad.left,
            origin_y: y + pad.top,
            content_w,
            pad,
            gap,
            fixed_h: Some(content_h),
            fill_h: content_h,
            used_main: 0.0,
            has_child: false,
            max_child_h: 0.0,
            spacers: Vec::new(),
            grid_cols: 1,
            grid_col: 0,
            grid_row_max_h: 0.0,
            center_x: false,
            align_center: true,
        });
        self.scope.push(id);
        build(self);
        self.scope.pop();
        self.close_frame();
    }

    /// Equal-width grid with `columns` columns and a custom gap; height hugs content.
    pub fn grid(
        &mut self,
        id: impl Into<Id>,
        columns: usize,
        gap: f32,
        build: impl FnOnce(&mut UiFrame<'_>),
    ) {
        let columns = columns.max(1);
        let id = self.scoped(id.into());
        self.open_container_impl(
            id,
            NodeKind::Grid,
            CKind::Grid,
            SizeReq::Fill,
            SizeReq::Auto,
            0.0,
            gap,
            Insets::ZERO,
            false,
            false,
        );
        if let Some(frame) = self.stack.last_mut() {
            frame.grid_cols = columns;
        }
        self.scope.push(id);
        build(self);
        self.scope.pop();
        self.close_frame();
    }

    fn frame_style_node(style: FrameStyle) -> NodeKind {
        NodeKind::Frame { style }
    }

    /// Generic framed column (fill, border, radius, padding, gap) with auto height.
    pub fn frame_box(
        &mut self,
        id: impl Into<Id>,
        style: FrameStyle,
        build: impl FnOnce(&mut UiFrame<'_>),
    ) {
        let id = self.scoped(id.into());
        self.open_container_impl(
            id,
            Self::frame_style_node(style),
            CKind::Column,
            SizeReq::Fill,
            SizeReq::Auto,
            0.0,
            style.gap,
            style.padding,
            false,
            false,
        );
        self.scope.push(id);
        build(self);
        self.scope.pop();
        self.close_frame();
    }

    /// Generic framed column that fills the available height.
    pub fn frame_box_fill(
        &mut self,
        id: impl Into<Id>,
        style: FrameStyle,
        build: impl FnOnce(&mut UiFrame<'_>),
    ) {
        let id = self.scoped(id.into());
        self.open_container_impl(
            id,
            Self::frame_style_node(style),
            CKind::Column,
            SizeReq::Fill,
            SizeReq::Fill,
            0.0,
            style.gap,
            style.padding,
            false,
            false,
        );
        self.scope.push(id);
        build(self);
        self.scope.pop();
        self.close_frame();
    }

    fn panel_style(&self) -> FrameStyle {
        let t = self.theme;
        let border_w = if t.is_high_contrast() {
            2.0
        } else {
            t.strokes.hairline
        };
        FrameStyle::new()
            .fill(t.surfaces.panel)
            .border(border_w, t.borders.default)
            .padding(Insets::all(t.spacing.md))
            .gap(t.spacing.sm)
    }

    /// Panel container: `bg.panel`, 1 DIP `border.default` outline (2 DIP in HC), 12 DIP padding,
    /// 8 DIP gap, fills width and hugs content height.
    pub fn panel(&mut self, id: impl Into<Id>, build: impl FnOnce(&mut UiFrame<'_>)) {
        let style = self.panel_style();
        self.frame_box(id, style, build);
    }

    /// Panel that fills the available height.
    pub fn panel_fill(&mut self, id: impl Into<Id>, build: impl FnOnce(&mut UiFrame<'_>)) {
        let style = self.panel_style();
        self.frame_box_fill(id, style, build);
    }

    fn card_style(&self) -> FrameStyle {
        let t = self.theme;
        let border_w = if t.is_high_contrast() {
            2.0
        } else {
            t.strokes.hairline
        };
        FrameStyle::new()
            .fill(t.surfaces.raised)
            .border(border_w, t.borders.default)
            .radius(t.radii.md)
            .padding(Insets::all(t.spacing.md))
            .gap(t.spacing.sm)
    }

    /// Raised card container (`bg.raised`, `radius.md`, border, 12 DIP padding).
    pub fn card(&mut self, id: impl Into<Id>, build: impl FnOnce(&mut UiFrame<'_>)) {
        let style = self.card_style();
        self.frame_box(id, style, build);
    }

    /// Raised card that fills the available height.
    pub fn card_fill(&mut self, id: impl Into<Id>, build: impl FnOnce(&mut UiFrame<'_>)) {
        let style = self.card_style();
        self.frame_box_fill(id, style, build);
    }

    /// Top bar / toolbar: 40 DIP high row, `bg.panel` surface, bottom divider, centered children.
    pub fn toolbar(&mut self, id: impl Into<Id>, build: impl FnOnce(&mut UiFrame<'_>)) {
        let id = self.scoped(id.into());
        let height = self.theme.sizes.topbar_height;
        let pad = Insets::symmetric(self.theme.spacing.sm, 0.0);
        self.open_container_impl(
            id,
            NodeKind::Toolbar { surface: true },
            CKind::Row,
            SizeReq::Fill,
            SizeReq::Fixed(height),
            0.0,
            self.theme.spacing.sm,
            pad,
            false,
            true,
        );
        self.scope.push(id);
        build(self);
        self.scope.pop();
        self.close_frame();
    }

    /// Status strip: 24 DIP high row, `bg.panel` surface, top divider, centered children.
    pub fn status_bar(&mut self, id: impl Into<Id>, build: impl FnOnce(&mut UiFrame<'_>)) {
        let id = self.scoped(id.into());
        let height = self.theme.sizes.statusbar_height;
        let pad = Insets::symmetric(self.theme.spacing.sm, 0.0);
        self.open_container_impl(
            id,
            NodeKind::StatusBar { surface: true },
            CKind::Row,
            SizeReq::Fill,
            SizeReq::Fixed(height),
            0.0,
            self.theme.spacing.md,
            pad,
            false,
            true,
        );
        self.scope.push(id);
        build(self);
        self.scope.pop();
        self.close_frame();
    }

    /// Vertically scrolling area filling its parent; content is clipped and scrolled with the
    /// mouse wheel, the overlay scrollbar or [`Ui::set_scroll_offset`](crate::Ui::set_scroll_offset).
    pub fn scroll_area(&mut self, id: impl Into<Id>, build: impl FnOnce(&mut UiFrame<'_>)) {
        let id = self.scoped(id.into());
        let rect = self.alloc_leaf(SizeReq::Fill, SizeReq::Fill, 0.0, |_| 0.0);
        let viewport_h = rect.h;
        let node = Node::new(id, NodeKind::ScrollArea(ScrollData::default()), rect);
        let mut node = node;
        node.disabled = self.is_disabled();
        node.layer = Layer::Base;
        let idx = self.attach_leaf(node);
        // The scroll node clips its own children; intersect with the parent's clip.
        let parent_clip = self
            .tree
            .nodes
            .get(idx)
            .and_then(|n| n.parent)
            .and_then(|p| self.tree.nodes[p].clip);
        let clip = parent_clip
            .and_then(|pc| pc.intersect(&rect))
            .unwrap_or(rect);
        self.tree.nodes[idx].clip = Some(clip);
        let pad = 4.0_f32;
        let content_w = (rect.w - 2.0 * pad).max(0.0);
        self.stack.push(CFrame {
            node: idx,
            kind: CKind::Scroll,
            attached: false,
            origin_x: rect.x + pad,
            origin_y: rect.y + pad,
            content_w,
            pad: Insets::ZERO,
            gap: 8.0,
            fixed_h: None,
            fill_h: (viewport_h - 2.0 * pad).max(0.0),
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
        self.scope.push(id);
        build(self);
        self.scope.pop();
        let frame = self.stack.pop();
        let Some(_frame) = frame else {
            return;
        };
        // Derive scrollable height from the deepest descendant bounds so nested column
        // containers never hide their last rows behind an underestimated max scroll offset.
        let mut stack = self.tree.nodes[idx].children.clone();
        let mut bottom = rect.y;
        while let Some(child) = stack.pop() {
            bottom = bottom.max(self.tree.nodes[child].rect.bottom());
            stack.extend(self.tree.nodes[child].children.iter().copied());
        }
        let total_h = (bottom - rect.y + 2.0 * pad).max(0.0);
        let max_scroll = (total_h - viewport_h).max(0.0);
        let node_state = self.state.node(id);
        if !node_state.scroll_initialized {
            node_state.scroll = 0.0;
            node_state.scroll_initialized = true;
        }
        node_state.scroll = node_state.scroll.clamp(0.0, max_scroll);
        let offset = node_state.scroll;
        if offset > 0.0 {
            for child in self.tree.nodes[idx].children.clone() {
                translate_nodes(&mut self.tree.nodes, child, 0.0, -offset);
                // `translate_nodes` moves inherited clips together with their nodes. Restore
                // each child's pre-scroll clip and intersect it with the unshifted scroll
                // viewport so scrolling reveals content instead of shrinking the viewport.
                restore_scroll_clips(&mut self.tree.nodes, child, clip, offset);
            }
        }
        let node = &mut self.tree.nodes[idx];
        node.kind = NodeKind::ScrollArea(ScrollData {
            content_h: total_h,
            viewport_h,
        });
        node.hit = node.rect;
    }

    /// Virtualized vertical list: only rows intersecting the viewport plus `overscan` rows are
    /// built by `build_row`. The list is one focus stop; clicks, Up/Down/Home/End/PageUp/PageDown
    /// change the selection and scroll it into view.
    pub fn virtual_list(
        &mut self,
        id: impl Into<Id>,
        config: VirtualListConfig,
        mut build_row: impl FnMut(&mut UiFrame<'_>, usize),
    ) {
        let id = self.scoped(id.into());
        let row_h = config.row_height.max(1.0);
        let count = config.item_count;
        let overscan = config.overscan;
        let content_h = (count as f32) * row_h;
        let hreq = match config.height {
            Some(h) => SizeReq::Fixed(h),
            None => SizeReq::Fill,
        };
        let rect = self.alloc_leaf(SizeReq::Fill, hreq, 0.0, |_| config.height.unwrap_or(0.0));
        let viewport_h = rect.h;
        // Effective selection. Scrolling into view happens only when the effective selection
        // (or the item count) actually changed; wheel / scrollbar scrolling with an unchanged
        // selection is never snapped back.
        let (selected, ensure_visible) = {
            let text_child = self.state.node(id);
            let list = text_child.list.get_or_insert_with(ListState::default);
            if !list.initialized {
                list.selected = config.selected;
                list.last_passed = Some(config.selected);
                list.initialized = true;
            } else if list.last_passed != Some(config.selected) {
                list.selected = config.selected;
                list.last_passed = Some(config.selected);
            }
            let selected = list.selected;
            let mut ensure_visible = false;
            if list.last_count != Some(count) {
                list.last_count = Some(count);
                ensure_visible = true;
            }
            if list.last_auto_scroll != Some(selected) {
                list.last_auto_scroll = Some(selected);
                ensure_visible = true;
            }
            (selected, ensure_visible)
        };
        let max_scroll = (content_h - viewport_h).max(0.0);
        {
            let node_state = self.state.node(id);
            if !node_state.scroll_initialized {
                node_state.scroll = 0.0;
                node_state.scroll_initialized = true;
            }
            if ensure_visible {
                if let Some(sel) = selected {
                    let sel_top = (sel as f32) * row_h;
                    let sel_bottom = sel_top + row_h;
                    if sel_top < node_state.scroll {
                        node_state.scroll = sel_top;
                    } else if sel_bottom > node_state.scroll + viewport_h {
                        node_state.scroll = sel_bottom - viewport_h;
                    }
                }
            }
            node_state.scroll = node_state.scroll.clamp(0.0, max_scroll);
        }
        let offset = self.state.node_ref(id).map_or(0.0, |s| s.scroll);
        let parent_clip = self
            .stack
            .last()
            .map(|f| f.node)
            .and_then(|p| self.tree.nodes[p].clip);
        let clip = parent_clip
            .and_then(|pc| pc.intersect(&rect))
            .unwrap_or(rect);
        let mut node = Node::new(
            id,
            NodeKind::VirtualList(VirtualListData {
                row_height: row_h,
                item_count: count,
                rows: Vec::new(),
                content_h,
                viewport_h,
            }),
            rect,
        );
        node.disabled = self.is_disabled();
        node.clip = Some(clip);
        let node_idx = self.attach_leaf(node);
        // Realize visible rows (+overscan).
        let mut rows: Vec<RowEntry> = Vec::new();
        if count > 0 && viewport_h > 0.0 {
            let first_visible = ((offset / row_h).floor().max(0.0) as usize).min(count);
            let last_visible = ((((offset + viewport_h) / row_h).ceil().max(0.0) as usize)
                .min(count))
            .max(first_visible);
            let first = first_visible.saturating_sub(overscan);
            let last = (last_visible + overscan).min(count);
            let pad_x = 8.0_f32;
            self.scope.push(id);
            let saved_auto = self.auto_seq;
            for index in first..last {
                let row_y = rect.y + (index as f32) * row_h - offset;
                let row_rect = LRect::new(rect.x, row_y, rect.w, row_h);
                let mut row_node = Node::new(
                    id.derive(Id::new(&format!("row#{index}"))),
                    NodeKind::Row,
                    row_rect,
                );
                row_node.interactive = false;
                row_node.focusable = false;
                row_node.layer = Layer::Base;
                row_node.clip = Some(clip);
                row_node.parent = Some(node_idx);
                row_node.row_index = Some(index);
                row_node.disabled = self.is_disabled();
                let row_idx = self.tree.add_node(row_node);
                self.tree.nodes[node_idx].children.push(row_idx);
                self.stack.push(CFrame {
                    node: row_idx,
                    kind: CKind::Row,
                    attached: false,
                    origin_x: rect.x + pad_x,
                    origin_y: row_y,
                    // Reserve 6 DIP on the right for the overlay scrollbar lane.
                    content_w: (rect.w - 2.0 * pad_x - 6.0).max(0.0),
                    pad: Insets::ZERO,
                    gap: 8.0,
                    fixed_h: Some(row_h),
                    fill_h: row_h,
                    used_main: 0.0,
                    has_child: false,
                    max_child_h: 0.0,
                    spacers: Vec::new(),
                    grid_cols: 1,
                    grid_col: 0,
                    grid_row_max_h: 0.0,
                    center_x: false,
                    align_center: true,
                });
                self.scope.push(id.derive(Id::new(&format!("row#{index}"))));
                self.auto_seq = 0;
                build_row(self, index);
                self.scope.pop();
                self.close_frame();
                rows.push(RowEntry {
                    index,
                    node: row_idx,
                });
            }
            self.scope.pop();
            self.auto_seq = saved_auto;
        }
        if let NodeKind::VirtualList(data) = &mut self.tree.nodes[node_idx].kind {
            data.rows = rows;
        }
    }

    /// Horizontal split: `first` on the left with `size` logical width, a draggable splitter
    /// handle, then `second` filling the rest. `size` is clamped to `min..=max`; dragging and
    /// keyboard resizing emit [`UiAction::SplitterChanged`](crate::UiAction::SplitterChanged) and
    /// the effective size is returned by [`Ui::splitter_size`](crate::Ui::splitter_size).
    pub fn split_h(
        &mut self,
        id: impl Into<Id>,
        size: f32,
        min: f32,
        max: f32,
        first: impl FnOnce(&mut UiFrame<'_>),
        second: impl FnOnce(&mut UiFrame<'_>),
    ) {
        self.split_impl(
            id.into(),
            Orientation::Horizontal,
            size,
            min,
            max,
            first,
            second,
        );
    }

    /// Vertical split: `first` on top with `size` logical height, a draggable splitter handle,
    /// then `second` filling the rest.
    pub fn split_v(
        &mut self,
        id: impl Into<Id>,
        size: f32,
        min: f32,
        max: f32,
        first: impl FnOnce(&mut UiFrame<'_>),
        second: impl FnOnce(&mut UiFrame<'_>),
    ) {
        self.split_impl(
            id.into(),
            Orientation::Vertical,
            size,
            min,
            max,
            first,
            second,
        );
    }

    fn split_impl(
        &mut self,
        local: Id,
        orientation: Orientation,
        size: f32,
        min: f32,
        max: f32,
        first: impl FnOnce(&mut UiFrame<'_>),
        second: impl FnOnce(&mut UiFrame<'_>),
    ) {
        let id = self.scoped(local);
        let rect = self.alloc_leaf(SizeReq::Fill, SizeReq::Fill, 0.0, |_| 0.0);
        let total = if orientation == Orientation::Horizontal {
            rect.w
        } else {
            rect.h
        };
        let handle = self.theme.sizes.splitter;
        let hit = self.theme.sizes.splitter_hit.max(handle);
        // Non-finite bounds fall back to sensible defaults so NaN never reaches layout geometry.
        let total = if total.is_finite() {
            total.max(0.0)
        } else {
            0.0
        };
        let min_req = if min.is_finite() { min } else { 0.0 };
        let max_req = if max.is_finite() { max } else { total };
        let size_req = if size.is_finite() { size } else { min_req };
        let min_eff = min_req.max(24.0);
        let max_eff = max_req
            .max(min_eff)
            .min((total - handle - 24.0).max(min_eff))
            .max(min_eff);
        // Effective size state.
        let effective = {
            let node_state = self.state.node(id);
            let split = node_state.split.get_or_insert_with(SplitState::default);
            if !split.initialized {
                split.size = size_req;
                split.default_size = size_req;
                split.last_passed = Some(size);
                split.initialized = true;
            } else if split.last_passed != Some(size) {
                split.size = size_req;
                split.last_passed = Some(size);
            }
            split.size = if split.size.is_finite() {
                split.size.clamp(min_eff, max_eff)
            } else {
                min_eff
            };
            split.size
        };
        let default_size = self
            .state
            .node_ref(id)
            .and_then(|s| s.split.as_ref())
            .map_or(size_req, |s| s.default_size);
        let default_size = if default_size.is_finite() {
            default_size.clamp(min_eff, max_eff)
        } else {
            min_eff
        };
        let (handle_rect, hit_rect, first_rect, second_rect) = match orientation {
            Orientation::Horizontal => (
                LRect::new(rect.x + effective, rect.y, handle, rect.h),
                LRect::new(
                    rect.x + effective + handle * 0.5 - hit * 0.5,
                    rect.y,
                    hit,
                    rect.h,
                ),
                LRect::new(rect.x, rect.y, effective, rect.h),
                LRect::new(
                    rect.x + effective + handle,
                    rect.y,
                    (rect.w - effective - handle).max(0.0),
                    rect.h,
                ),
            ),
            Orientation::Vertical => (
                LRect::new(rect.x, rect.y + effective, rect.w, handle),
                LRect::new(
                    rect.x,
                    rect.y + effective + handle * 0.5 - hit * 0.5,
                    rect.w,
                    hit,
                ),
                LRect::new(rect.x, rect.y, rect.w, effective),
                LRect::new(
                    rect.x,
                    rect.y + effective + handle,
                    rect.w,
                    (rect.h - effective - handle).max(0.0),
                ),
            ),
        };
        let mut node = Node::new(
            id,
            NodeKind::Split(SplitData {
                orientation,
                size: effective,
                min: min_eff,
                max: max_eff,
                handle_rect,
                default_size,
            }),
            rect,
        );
        node.hit = hit_rect;
        node.disabled = self.is_disabled();
        let split_idx = self.attach_leaf(node);
        let parent_clip = self.tree.nodes[split_idx].clip;
        self.scope.push(id);
        self.build_split_part(split_idx, parent_clip, "first", first_rect, first);
        self.build_split_part(split_idx, parent_clip, "second", second_rect, second);
        self.scope.pop();
    }

    fn build_split_part(
        &mut self,
        split_idx: usize,
        parent_clip: Option<LRect>,
        suffix: &str,
        part_rect: LRect,
        build: impl FnOnce(&mut UiFrame<'_>),
    ) {
        let id = self.tree.nodes[split_idx].id;
        let mut part = Node::new(id.child(suffix), NodeKind::Column, part_rect);
        part.interactive = false;
        part.focusable = false;
        part.disabled = self.is_disabled();
        part.clip = parent_clip;
        part.parent = Some(split_idx);
        let part_idx = self.tree.add_node(part);
        self.tree.nodes[split_idx].children.push(part_idx);
        self.stack.push(CFrame {
            node: part_idx,
            kind: CKind::Column,
            attached: false,
            origin_x: part_rect.x,
            origin_y: part_rect.y,
            content_w: part_rect.w,
            pad: Insets::ZERO,
            gap: 8.0,
            fixed_h: Some(part_rect.h),
            fill_h: part_rect.h,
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
        build(self);
        self.close_frame();
        let part_node = &mut self.tree.nodes[part_idx];
        part_node.rect = part_rect;
        part_node.hit = part_rect;
    }

    /// Wraps a widget (or group of widgets) in a tooltip shown after a 400 ms hover or keyboard
    /// focus dwell. The wrapper is transparent to layout: children are laid out in the current
    /// container and the tooltip node adopts their bounding rectangle.
    pub fn tooltip(&mut self, text: &str, build: impl FnOnce(&mut UiFrame<'_>)) {
        let seq = self.tooltip_seq;
        self.tooltip_seq += 1;
        let tid = self.scoped(Id::new(&format!("tooltip#{seq}")));
        let Some(parent_idx) = self.stack.last().map(|f| f.node) else {
            build(self);
            return;
        };
        let before_children = self.tree.nodes[parent_idx].children.len();
        build(self);
        let new_children: Vec<usize> =
            self.tree.nodes[parent_idx].children[before_children..].to_vec();
        if new_children.is_empty() {
            return;
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for &child in &new_children {
            let rect = self.tree.nodes[child].rect;
            min_x = min_x.min(rect.x);
            min_y = min_y.min(rect.y);
            max_x = max_x.max(rect.right());
            max_y = max_y.max(rect.bottom());
        }
        let rect = LRect::new(
            min_x,
            min_y,
            (max_x - min_x).max(0.0),
            (max_y - min_y).max(0.0),
        );
        self.tree.nodes[parent_idx]
            .children
            .truncate(before_children);
        let mut node = Node::new(
            tid,
            NodeKind::Tooltip {
                text: text.to_owned(),
            },
            rect,
        );
        node.interactive = false;
        node.focusable = false;
        node.children = new_children.clone();
        node.parent = Some(parent_idx);
        node.clip = self.tree.nodes[parent_idx].clip;
        let tooltip_idx = self.tree.add_node(node);
        for &child in &new_children {
            self.tree.nodes[child].parent = Some(tooltip_idx);
        }
        self.tree.nodes[parent_idx].children.push(tooltip_idx);
        self.tree.tooltips.push(tooltip_idx);
    }

    /// Disables every widget built inside `build`: disabled widgets are dimmed, skipped by
    /// focus navigation, ignore input and expose the disabled state in semantics.
    pub fn with_enabled(&mut self, enabled: bool, build: impl FnOnce(&mut UiFrame<'_>)) {
        if !enabled {
            self.disabled_depth += 1;
        }
        build(self);
        if !enabled {
            self.disabled_depth -= 1;
        }
    }

    /// Convenience alias for `with_enabled(false, build)`.
    pub fn disabled(&mut self, build: impl FnOnce(&mut UiFrame<'_>)) {
        self.with_enabled(false, build);
    }

    // ----- spacers ----------------------------------------------------------------------

    /// Flexible spacer: in a row it pushes following children to the right; in a column it
    /// consumes remaining height when the column is height-filled.
    pub fn spacer(&mut self) {
        let in_row = self
            .stack
            .last()
            .is_some_and(|frame| frame.kind == CKind::Row);
        // In a row the spacer is a zero-width flex placeholder that finalize_row widens to the
        // remaining space (so following children are laid out before the distribution is known);
        // in a column or stack it simply consumes the remaining height/space.
        let rect = if in_row {
            self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, 0.0, |_| 0.0)
        } else {
            self.alloc_leaf(SizeReq::Fill, SizeReq::Fill, 0.0, |_| 0.0)
        };
        let mut node = Node::new(
            self.auto_id("spacer"),
            NodeKind::Spacer { flex: true },
            rect,
        );
        node.interactive = false;
        node.focusable = false;
        let idx = self.attach_leaf(node);
        if let Some(frame) = self.stack.last_mut() {
            if frame.kind == CKind::Row {
                frame.spacers.push(idx);
            }
        }
    }

    /// Fixed-size empty space.
    pub fn space(&mut self, width: f32, height: f32) {
        let rect = self.alloc_leaf(SizeReq::Fixed(width), SizeReq::Fixed(height), width, |_| {
            height
        });
        let mut node = Node::new(
            self.auto_id("space"),
            NodeKind::Spacer { flex: false },
            rect,
        );
        node.interactive = false;
        node.focusable = false;
        self.attach_leaf(node);
    }

    // ----- text -------------------------------------------------------------------------

    fn auto_width(&self, natural_w: f32) -> f32 {
        match self.stack.last() {
            Some(frame) => compute_slot(frame, SizeReq::Auto, natural_w).w,
            None => 0.0,
        }
    }

    fn label_impl(&mut self, text: &str, token: TypeToken, color: Color, wrap: bool) -> Id {
        let natural = self.natural_line_width(text, token);
        let target_w = self.auto_width(natural);
        let height = if wrap {
            self.block_height(text, token, target_w, true, false)
        } else {
            self.block_height(text, token, target_w.max(1.0), false, true)
        };
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, natural, |_| height);
        let id = self.auto_id("label");
        let mut node = Node::new(
            id,
            NodeKind::Label {
                text: text.to_owned(),
                token,
                color,
                wrap,
                center: false,
            },
            rect,
        );
        node.interactive = false;
        node.focusable = false;
        self.attach_leaf(node);
        id
    }

    /// Wrapping body label in `text.primary`.
    pub fn label(&mut self, text: &str) -> Id {
        self.label_impl(text, TypeToken::Body, self.theme.text.primary, true)
    }

    /// Wrapping body label in `text.secondary`.
    pub fn label_secondary(&mut self, text: &str) -> Id {
        self.label_impl(text, TypeToken::Body, self.theme.text.secondary, true)
    }

    /// Wrapping body label in `text.muted`.
    pub fn label_muted(&mut self, text: &str) -> Id {
        self.label_impl(text, TypeToken::Body, self.theme.text.muted, true)
    }

    /// Semibold body label.
    pub fn label_strong(&mut self, text: &str) -> Id {
        self.label_impl(text, TypeToken::BodyStrong, self.theme.text.primary, true)
    }

    /// Single-line label whose matched byte ranges are drawn in bold and a highlight colour.
    ///
    /// `ranges` are byte offsets in `text` (typically produced by the pure symbol search engine).
    /// Invalid or overlapping ranges are ignored gracefully so untrusted descriptions never
    /// panic the renderer. Used by the symbol search result rows to bold the matched text.
    pub fn label_highlighted(
        &mut self,
        text: &str,
        ranges: &[(usize, usize)],
        normal: Color,
        highlight: Color,
    ) -> Id {
        let segments = highlighted_segments(text, ranges);
        let mut widths = Vec::with_capacity(segments.len());
        let mut natural = 0.0_f32;
        let mut height = 0.0_f32;
        for (slice, bold) in &segments {
            let token = if *bold {
                TypeToken::BodyStrong
            } else {
                TypeToken::Body
            };
            let (width, _) = self.measure(slice, token);
            widths.push(width);
            natural += width;
            height = height.max(self.theme.line_height(token, self.tree.text_scale));
        }
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, natural, |_| height);
        let mut items = Vec::new();
        {
            let mut painter = Painter::new(
                &mut items,
                0.0,
                0.0,
                rect.w,
                rect.h,
                safe_dpi(self.tree.dpi),
                self.tree.text_scale,
                self.theme,
            );
            let mut x = 0.0_f32;
            for ((slice, bold), width) in segments.iter().zip(widths) {
                let token = if *bold {
                    TypeToken::BodyStrong
                } else {
                    TypeToken::Body
                };
                let color = if *bold { highlight } else { normal };
                painter.text_with(
                    x,
                    0.0,
                    None,
                    slice,
                    token,
                    color,
                    ochart_render::TextAlign::Left,
                    false,
                    false,
                );
                x += width;
            }
            painter.finish();
        }
        let id = self.auto_id("highlighted_label");
        let mut node = Node::new(id, NodeKind::Custom { items }, rect);
        node.interactive = false;
        node.focusable = false;
        self.attach_leaf(node);
        id
    }
    /// Single-line label that ellipsizes when constrained.
    pub fn label_ellipsis(&mut self, text: &str) -> Id {
        self.label_impl(text, TypeToken::Body, self.theme.text.primary, false)
    }

    /// Caption label (11 DIP medium).
    pub fn caption(&mut self, text: &str) -> Id {
        self.label_impl(text, TypeToken::Caption, self.theme.text.muted, true)
    }

    /// Small dialog / section heading (15 DIP semibold).
    pub fn subheading(&mut self, text: &str) -> Id {
        self.label_impl(text, TypeToken::TitleSm, self.theme.text.primary, true)
    }

    /// Dialog title label (18 DIP semibold).
    pub fn title(&mut self, text: &str) -> Id {
        self.label_impl(text, TypeToken::Title, self.theme.text.primary, true)
    }

    /// Large heading (22 DIP semibold).
    pub fn heading(&mut self, text: &str) -> Id {
        self.label_impl(text, TypeToken::Heading, self.theme.text.primary, true)
    }

    /// Monospace text (12 DIP).
    pub fn mono(&mut self, text: &str) -> Id {
        self.label_impl(text, TypeToken::Mono, self.theme.text.primary, true)
    }

    /// Wrapping label with an explicit typography token and colour.
    pub fn styled_text(&mut self, text: &str, token: TypeToken, color: Color) -> Id {
        self.label_impl(text, token, color, true)
    }

    /// Small rounded badge/pill (caption typography) that hugs its label, for example a
    /// market-type tag in a list row. Non-interactive; exposes its label as read-only text
    /// semantics.
    pub fn badge(
        &mut self,
        id: impl Into<Id>,
        label: &str,
        fg: Color,
        bg: Color,
        border: Color,
    ) -> Id {
        let id = self.scoped(id.into());
        let (text_w, _) = self.measure(label, TypeToken::Caption);
        let line_h = self
            .theme
            .line_height(TypeToken::Caption, self.tree.text_scale);
        let pad_x = self.theme.spacing.xs + 2.0;
        let pad_y = self.theme.spacing.xxs;
        let width = text_w + 2.0 * pad_x;
        let height = line_h + 2.0 * pad_y;
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, width, |_| height);
        let mut node = Node::new(
            id,
            NodeKind::Badge {
                label: label.to_owned(),
                fg,
                bg,
                border,
            },
            rect,
        );
        node.interactive = false;
        node.focusable = false;
        self.attach_leaf(node);
        id
    }

    // ----- buttons ----------------------------------------------------------------------

    fn button_impl(
        &mut self,
        local: Id,
        label: &str,
        variant: ButtonVariant,
        icon: Option<BuiltinIcon>,
    ) -> Id {
        let id = self.scoped(local);
        let (text_w, _) = self.measure(label, TypeToken::BodyStrong);
        let line_h = self
            .theme
            .line_height(TypeToken::Body, self.tree.text_scale);
        let height = self
            .theme
            .sizes
            .control_md
            .max(line_h + 2.0 * self.theme.spacing.xs);
        let pad_x = self.theme.spacing.md;
        let icon_w = if icon.is_some() {
            self.theme.spacing.lg + self.theme.spacing.xxs * 3.0
        } else {
            0.0
        };
        let natural_w = (pad_x * 2.0 + icon_w + text_w).max(self.theme.sizes.button_min_width);
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, natural_w, |_| height);
        let mut node = Node::new(
            id,
            NodeKind::Button {
                label: label.to_owned(),
                variant,
                icon,
            },
            rect,
        );
        node.disabled = self.is_disabled();
        self.attach_leaf(node);
        id
    }

    /// Default neutral button (28 DIP high, minimum width 72 DIP).
    pub fn button(&mut self, id: impl Into<Id>, label: &str) -> Id {
        self.button_impl(id.into(), label, ButtonVariant::Default, None)
    }

    /// Primary accent button.
    pub fn primary_button(&mut self, id: impl Into<Id>, label: &str) -> Id {
        self.button_impl(id.into(), label, ButtonVariant::Primary, None)
    }

    /// Destructive danger button.
    pub fn danger_button(&mut self, id: impl Into<Id>, label: &str) -> Id {
        self.button_impl(id.into(), label, ButtonVariant::Danger, None)
    }

    /// Default button with a leading built-in icon.
    pub fn button_with_icon(&mut self, id: impl Into<Id>, icon: BuiltinIcon, label: &str) -> Id {
        self.button_impl(id.into(), label, ButtonVariant::Default, Some(icon))
    }

    /// Flat inline text button with the exact metrics of a semibold body label and no chrome
    /// at rest (a subtle hover/press fill and the keyboard focus ring appear on interaction).
    /// Emits [`UiAction::Clicked`](crate::UiAction::Clicked) like any other button; used for
    /// clickable inline labels such as the pane header symbol.
    pub fn link_button(&mut self, id: impl Into<Id>, label: &str) -> Id {
        let id = self.scoped(id.into());
        let natural = self.natural_line_width(label, TypeToken::BodyStrong);
        let target_w = self.auto_width(natural);
        let height = self.block_height(label, TypeToken::BodyStrong, target_w, true, false);
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, natural, |_| height);
        let mut node = Node::new(
            id,
            NodeKind::Button {
                label: label.to_owned(),
                variant: ButtonVariant::Ghost,
                icon: None,
            },
            rect,
        );
        node.disabled = self.is_disabled();
        self.attach_leaf(node);
        id
    }

    /// Square 28x28 icon-only button; `name` is the accessible name and tooltip text.
    pub fn icon_button(&mut self, id: impl Into<Id>, icon: BuiltinIcon, name: &str) -> Id {
        self.icon_button_state(id, icon, name, false)
    }

    /// Icon-only button with an explicit active/toggled look: the accent-tinted background and
    /// accent icon colour stay visible while `active` is true (used by the favourites toolbar).
    /// Emits [`UiAction::Clicked`](crate::UiAction::Clicked) like [`Self::icon_button`] and keeps
    /// the same fixed [`control_md`](crate::theme::Sizes::control_md) hit rectangle.
    pub fn icon_button_active(
        &mut self,
        id: impl Into<Id>,
        icon: BuiltinIcon,
        name: &str,
        active: bool,
    ) -> Id {
        self.icon_button_state(id, icon, name, active)
    }

    fn icon_button_state(
        &mut self,
        id: impl Into<Id>,
        icon: BuiltinIcon,
        name: &str,
        active: bool,
    ) -> Id {
        let id = self.scoped(id.into());
        let size = self.theme.sizes.control_md;
        let rect = self.alloc_leaf(SizeReq::Fixed(size), SizeReq::Fixed(size), size, |_| size);
        let mut node = Node::new(
            id,
            NodeKind::IconButton {
                icon,
                name: name.to_owned(),
                active,
            },
            rect,
        );
        node.disabled = self.is_disabled();
        self.attach_leaf(node);
        id
    }

    // ----- toggles, radios, tabs --------------------------------------------------------

    /// Checkbox: toggled by click or Space; emits [`UiAction::Toggled`](crate::UiAction::Toggled).
    pub fn checkbox(&mut self, id: impl Into<Id>, checked: bool, label: &str) -> Id {
        let id = self.scoped(id.into());
        let (label_w, _) = self.measure(label, TypeToken::Body);
        let box_size = self.theme.sizes.checkbox;
        let gap = self.theme.spacing.sm;
        let natural_w = box_size + gap + label_w;
        let line_h = self
            .theme
            .line_height(TypeToken::Body, self.tree.text_scale);
        let height = self
            .theme
            .sizes
            .control_md
            .max(line_h + 2.0 * self.theme.spacing.xs);
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, natural_w, |_| height);
        let mut node = Node::new(
            id,
            NodeKind::Checkbox {
                label: label.to_owned(),
                checked,
            },
            rect,
        );
        node.disabled = self.is_disabled();
        self.attach_leaf(node);
        id
    }

    /// On/off switch: toggled by click or Space; emits
    /// [`UiAction::Toggled`](crate::UiAction::Toggled).
    pub fn toggle(&mut self, id: impl Into<Id>, on: bool, label: &str) -> Id {
        let id = self.scoped(id.into());
        let (label_w, _) = self.measure(label, TypeToken::Body);
        let natural_w = self.theme.sizes.toggle_w + self.theme.spacing.sm + label_w;
        let line_h = self
            .theme
            .line_height(TypeToken::Body, self.tree.text_scale);
        let height = self
            .theme
            .sizes
            .control_md
            .max(line_h + 2.0 * self.theme.spacing.xs);
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, natural_w, |_| height);
        let mut node = Node::new(
            id,
            NodeKind::Toggle {
                label: label.to_owned(),
                on,
            },
            rect,
        );
        node.disabled = self.is_disabled();
        self.attach_leaf(node);
        id
    }

    /// Vertical radio group; click or Up/Down/Left/Right changes the selection and emits
    /// [`UiAction::RadioSelected`](crate::UiAction::RadioSelected).
    pub fn radio_group<S: AsRef<str>>(
        &mut self,
        id: impl Into<Id>,
        options: &[S],
        selected: usize,
    ) -> Id {
        let id = self.scoped(id.into());
        let row_h = self.theme.sizes.row_tree;
        let mut natural_w = 0.0_f32;
        for option in options {
            let (w, _) = self.measure(option.as_ref(), TypeToken::Body);
            natural_w = natural_w.max(self.theme.sizes.checkbox + self.theme.spacing.sm + w);
        }
        let height = (options.len().max(1) as f32) * row_h;
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, natural_w, |_| height);
        let selected = if options.is_empty() {
            0
        } else {
            selected.min(options.len() - 1)
        };
        let mut node = Node::new(
            id,
            NodeKind::RadioGroup {
                options: options.iter().map(|o| o.as_ref().to_owned()).collect(),
                selected,
            },
            rect,
        );
        node.disabled = self.is_disabled();
        self.attach_leaf(node);
        id
    }

    /// Horizontal tab strip (32 DIP high, 80 DIP minimum tab width); click or Left/Right/Home/End
    /// selects a tab and emits [`UiAction::TabSelected`](crate::UiAction::TabSelected).
    pub fn tabs<S: AsRef<str>>(&mut self, id: impl Into<Id>, tabs: &[S], selected: usize) -> Id {
        self.tabs_impl(id.into(), tabs, selected, false)
    }

    /// Vertical tab list (32 DIP rows stacked down the left, at least 80 DIP wide); click or
    /// Up/Down/Left/Right/Home/End selects a tab and emits
    /// [`UiAction::TabSelected`](crate::UiAction::TabSelected). Semantics expose the same
    /// `TabList` / `Tab` roles with `selected` state as the horizontal strip.
    pub fn tabs_vertical<S: AsRef<str>>(
        &mut self,
        id: impl Into<Id>,
        tabs: &[S],
        selected: usize,
    ) -> Id {
        self.tabs_impl(id.into(), tabs, selected, true)
    }

    fn tabs_impl<S: AsRef<str>>(
        &mut self,
        id: Id,
        tabs: &[S],
        selected: usize,
        vertical: bool,
    ) -> Id {
        let id = self.scoped(id);
        let row_h = self.theme.sizes.tab_height;
        let pad_x = self.theme.spacing.md;
        let mut natural_w = 0.0_f32;
        for tab in tabs {
            let (w, _) = self.measure(tab.as_ref(), TypeToken::BodyStrong);
            let tab_w = (w + 2.0 * pad_x).max(self.theme.sizes.tab_min_width);
            if vertical {
                natural_w = natural_w.max(tab_w);
            } else {
                natural_w += tab_w;
            }
        }
        let selected = if tabs.is_empty() {
            0
        } else {
            selected.min(tabs.len() - 1)
        };
        let height = if vertical {
            (tabs.len().max(1) as f32) * row_h
        } else {
            row_h
        };
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, natural_w, |_| height);
        let mut node = Node::new(
            id,
            NodeKind::Tabs {
                tabs: tabs.iter().map(|t| t.as_ref().to_owned()).collect(),
                selected,
                vertical,
            },
            rect,
        );
        node.disabled = self.is_disabled();
        self.attach_leaf(node);
        id
    }

    /// Clickable colour swatch button (28 x 28 DIP): paints a rounded colour chip with a border
    /// and a selection ring when `selected`. Click, Space or Enter emits
    /// [`UiAction::Clicked`](crate::UiAction::Clicked); `name` is the accessible name (for
    /// example the hex value of a colour preset).
    pub fn swatch(&mut self, id: impl Into<Id>, color: Color, name: &str, selected: bool) -> Id {
        let id = self.scoped(id.into());
        let size = self.theme.sizes.control_md;
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, size, |_| size);
        let node = Node::new(
            id,
            NodeKind::Swatch {
                color,
                name: name.to_owned(),
                selected,
            },
            rect,
        );
        let mut node = node;
        node.disabled = self.is_disabled();
        self.attach_leaf(node);
        id
    }

    // ----- text & numeric inputs --------------------------------------------------------

    /// Single-line text input with the given placeholder and a 200 DIP width. The buffer lives
    /// in the toolkit; use [`Ui::text_value`](crate::Ui::text_value) and
    /// [`Ui::set_text`](crate::Ui::set_text) to read and synchronise it.
    pub fn text_input(&mut self, id: impl Into<Id>, placeholder: &str) -> Id {
        self.text_input_with(id, TextInputOptions::new(placeholder))
    }

    /// Single-line text input with explicit options (label, width or fill).
    pub fn text_input_with(&mut self, id: impl Into<Id>, options: TextInputOptions<'_>) -> Id {
        let id = self.scoped(id.into());
        let line_h = self
            .theme
            .line_height(TypeToken::Body, self.tree.text_scale);
        let height = self
            .theme
            .sizes
            .control_md
            .max(line_h + 2.0 * self.theme.spacing.xs);
        let wreq = if options.fill {
            SizeReq::Fill
        } else {
            SizeReq::Fixed(options.width)
        };
        let rect = self.alloc_leaf(wreq, SizeReq::Auto, options.width, |_| height);
        {
            let node_state = self.state.node(id);
            if node_state.text.is_none() {
                node_state.text = Some(TextBuffer::new());
            }
        }
        let mut node = Node::new(
            id,
            NodeKind::TextInput {
                placeholder: options.placeholder.to_owned(),
                label: options.label.map(str::to_owned),
            },
            rect,
        );
        node.disabled = self.is_disabled();
        self.attach_leaf(node);
        id
    }

    /// Numeric input with step buttons and Up/Down stepping (default options: step 1, 2 decimals).
    pub fn numeric_input(&mut self, id: impl Into<Id>, value: f64) -> Id {
        self.numeric_input_with(id, value, NumericInputOptions::new())
    }

    /// Numeric input with explicit range, step, decimals, label and width.
    pub fn numeric_input_with(
        &mut self,
        id: impl Into<Id>,
        value: f64,
        options: NumericInputOptions<'_>,
    ) -> Id {
        let id = self.scoped(id.into());
        // Non-finite bounds fall back to the default range; swapped bounds are ordered.
        let (min, max) = sanitize_numeric_range(options.min, options.max);
        let step = if options.step.is_finite() && options.step > 0.0 {
            options.step
        } else {
            1.0
        };
        let clamped = clamp_finite(value, min, max);
        let effective = {
            let node_state = self.state.node(id);
            let numeric = node_state.numeric.get_or_insert_with(NumericState::default);
            if !numeric.has_value {
                numeric.value = clamped;
                numeric.has_value = true;
                numeric.last_passed = Some(value);
                numeric.editing = false;
            } else if numeric.last_passed != Some(value) && !numeric.editing {
                numeric.value = clamped;
                numeric.last_passed = Some(value);
            }
            if numeric.editing {
                numeric.last_passed = Some(value);
            }
            if node_state.text.is_none() {
                node_state.text = Some(TextBuffer::new());
            }
            numeric.value
        };
        let line_h = self
            .theme
            .line_height(TypeToken::Body, self.tree.text_scale);
        let height = self
            .theme
            .sizes
            .control_md
            .max(line_h + 2.0 * self.theme.spacing.xs);
        let rect = self.alloc_leaf(
            SizeReq::Fixed(options.width),
            SizeReq::Auto,
            options.width,
            |_| height,
        );
        let mut node = Node::new(
            id,
            NodeKind::NumericInput {
                label: options.label.map(str::to_owned),
                min,
                max,
                step,
                decimals: options.decimals,
                value: effective,
            },
            rect,
        );
        node.disabled = self.is_disabled();
        self.attach_leaf(node);
        id
    }
}

fn safe_dpi(dpi: f32) -> f32 {
    if dpi.is_finite() && dpi > 0.0 {
        dpi
    } else {
        1.0
    }
}

/// Default numeric-input range bounds used when an option is non-finite.
const NUMERIC_DEFAULT_MIN: f64 = -1.0e12;
const NUMERIC_DEFAULT_MAX: f64 = 1.0e12;

/// Sanitises numeric-input bounds: non-finite values fall back to the default range and
/// reversed bounds are swapped, so `min <= max` always holds with finite values.
fn sanitize_numeric_range(min: f64, max: f64) -> (f64, f64) {
    let lo = if min.is_finite() {
        min
    } else {
        NUMERIC_DEFAULT_MIN
    };
    let hi = if max.is_finite() {
        max
    } else {
        NUMERIC_DEFAULT_MAX
    };
    if lo <= hi { (lo, hi) } else { (hi, lo) }
}

/// Clamps `value` into the finite, ordered range `min..=max`; non-finite input becomes `min`.
fn clamp_finite(value: f64, min: f64, max: f64) -> f64 {
    if value.is_finite() {
        if value < min {
            min
        } else if value > max {
            max
        } else {
            value
        }
    } else {
        min
    }
}
impl<'a> UiFrame<'a> {
    // ----- dropdown, slider, progress, spinner ------------------------------------------

    /// Dropdown / select with a 120 DIP closed width. Opens a popup list; selecting an option
    /// emits [`UiAction::DropdownSelected`](crate::UiAction::DropdownSelected).
    pub fn dropdown<S: AsRef<str>>(
        &mut self,
        id: impl Into<Id>,
        options: &[S],
        selected: usize,
    ) -> Id {
        self.dropdown_with(id, options, selected, DropdownOptions::new())
    }

    /// Dropdown with explicit width and accessible label.
    pub fn dropdown_with<S: AsRef<str>>(
        &mut self,
        id: impl Into<Id>,
        options: &[S],
        selected: usize,
        extra: DropdownOptions<'_>,
    ) -> Id {
        let id = self.scoped(id.into());
        let options: Vec<String> = options.iter().map(|o| o.as_ref().to_owned()).collect();
        let mut option_widths = Vec::with_capacity(options.len());
        let mut max_w = 0.0_f32;
        for option in &options {
            let (w, _) = self.measure(option, TypeToken::Body);
            option_widths.push(w);
            max_w = max_w.max(w);
        }
        let selected = if options.is_empty() {
            0
        } else {
            selected.min(options.len() - 1)
        };
        let line_h = self
            .theme
            .line_height(TypeToken::Body, self.tree.text_scale);
        let height = self
            .theme
            .sizes
            .control_md
            .max(line_h + 2.0 * self.theme.spacing.xs);
        let natural_w = max_w + 34.0;
        let width = extra.width.max(48.0);
        let rect = self.alloc_leaf(SizeReq::Fixed(width), SizeReq::Auto, natural_w, |_| height);
        let mut disabled: Vec<usize> = extra
            .disabled
            .into_iter()
            .filter(|index| *index < options.len())
            .collect();
        disabled.sort_unstable();
        disabled.dedup();
        let mut node = Node::new(
            id,
            NodeKind::Dropdown {
                options,
                selected,
                label: extra.label.map(str::to_owned),
                natural_w,
                disabled,
            },
            rect,
        );
        node.disabled = self.is_disabled();
        self.attach_leaf(node);
        id
    }

    /// Slider with default options (200 DIP wide, value shown, step as given).
    pub fn slider(&mut self, id: impl Into<Id>, value: f32, min: f32, max: f32, step: f32) -> Id {
        self.slider_with(id, value, min, max, step, SliderOptions::new())
    }

    /// Slider with explicit width, value visibility and label.
    pub fn slider_with(
        &mut self,
        id: impl Into<Id>,
        value: f32,
        min: f32,
        max: f32,
        step: f32,
        options: SliderOptions<'_>,
    ) -> Id {
        let id = self.scoped(id.into());
        let (min, max) = if min <= max { (min, max) } else { (max, min) };
        let min = if min.is_finite() { min } else { 0.0 };
        let max = if max.is_finite() && max > min {
            max
        } else {
            min + 1.0
        };
        let step = if step.is_finite() && step > 0.0 {
            step
        } else {
            (max - min) / 100.0
        };
        let clamped = clamp_f32(value, min, max);
        let effective = {
            let node_state = self.state.node(id);
            let slider = node_state.slider.get_or_insert_with(SliderState::default);
            if !slider.has_value {
                slider.value = clamped;
                slider.has_value = true;
                slider.last_passed = Some(value);
            } else if slider.last_passed != Some(value) {
                slider.value = clamped;
                slider.last_passed = Some(value);
            }
            slider.value.clamp(min, max)
        };
        let label_w = match options.label {
            Some(label) => self.measure(label, TypeToken::Body).0,
            None => 0.0,
        };
        let value_text = format_compact(effective);
        let value_w = if options.show_value {
            self.measure(&value_text, TypeToken::Small).0
        } else {
            0.0
        };
        let gap = self.theme.spacing.sm;
        let natural_w = label_w
            + if options.label.is_some() { gap } else { 0.0 }
            + options.width
            + if options.show_value {
                gap + value_w
            } else {
                0.0
            };
        let height = self.theme.sizes.control_md;
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, natural_w, |_| height);
        let track_x = rect.x + label_w + if options.label.is_some() { gap } else { 0.0 };
        let track = LRect::new(track_x, rect.y + (height - 4.0) * 0.5, options.width, 4.0);
        let mut node = Node::new(
            id,
            NodeKind::Slider {
                min,
                max,
                step,
                value: effective,
                show_value: options.show_value,
                label: options.label.map(str::to_owned),
                track,
            },
            rect,
        );
        node.disabled = self.is_disabled();
        self.attach_leaf(node);
        id
    }

    /// Determinate progress bar filling the available width (6 DIP track, optional label).
    pub fn progress(&mut self, id: impl Into<Id>, fraction: f32, label: Option<&str>) -> Id {
        let id = self.scoped(id.into());
        let fraction = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let height = self
            .theme
            .line_height(TypeToken::Small, self.tree.text_scale)
            .max(16.0);
        let rect = self.alloc_leaf(SizeReq::Fill, SizeReq::Auto, 0.0, |_| height);
        let mut node = Node::new(
            id,
            NodeKind::Progress {
                fraction,
                label: label.map(str::to_owned),
            },
            rect,
        );
        node.interactive = false;
        node.focusable = false;
        self.attach_leaf(node);
        id
    }

    /// Indeterminate spinner (one revolution per 900 ms; static under reduced motion) with an
    /// optional label.
    pub fn spinner(&mut self, id: impl Into<Id>, label: Option<&str>) -> Id {
        let id = self.scoped(id.into());
        let size = 16.0_f32;
        let (label_w, line_h) = match label {
            Some(text) => self.measure(text, TypeToken::Body),
            None => (
                0.0,
                self.theme
                    .line_height(TypeToken::Body, self.tree.text_scale),
            ),
        };
        let natural_w = size
            + if label.is_some() {
                self.theme.spacing.sm + label_w
            } else {
                0.0
            };
        let height = size.max(line_h);
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, natural_w, |_| height);
        let mut node = Node::new(
            id,
            NodeKind::Spinner {
                label: label.map(str::to_owned),
            },
            rect,
        );
        node.interactive = false;
        node.focusable = false;
        self.attach_leaf(node);
        id
    }

    // ----- empty state & custom paint ---------------------------------------------------

    /// Centered empty state: 32 DIP icon, title, wrapped hint and an optional primary action
    /// button. The action button uses the raw `action` id passed in the options.
    pub fn empty_state(&mut self, id: impl Into<Id>, options: EmptyStateOptions<'_>) -> Id {
        let id = self.scoped(id.into());
        let pad = Insets::symmetric(self.theme.spacing.xxl, self.theme.spacing.xxl);
        self.open_container_impl(
            id,
            NodeKind::Column,
            CKind::Column,
            SizeReq::Fill,
            SizeReq::Auto,
            0.0,
            8.0,
            pad,
            true,
            false,
        );
        self.scope.push(id);
        // Icon (32 DIP, muted, decorative).
        let icon_rect = self.alloc_leaf(SizeReq::Fixed(32.0), SizeReq::Fixed(32.0), 32.0, |_| 32.0);
        let mut items = Vec::new();
        {
            // Items are painted widget-local (origin 0,0) and offset by the node's final laid-out
            // rectangle at paint time, so they follow row flex, scrolling and modal centering.
            let mut painter = Painter::new(
                &mut items,
                0.0,
                0.0,
                icon_rect.w,
                icon_rect.h,
                safe_dpi(self.tree.dpi),
                self.tree.text_scale,
                self.theme,
            );
            paint_icon(
                &mut painter,
                options.icon,
                0.0,
                0.0,
                32.0,
                self.theme.text.muted,
            );
            painter.finish();
        }
        let icon_id = self.auto_id("empty.icon");
        let mut icon_node = Node::new(icon_id, NodeKind::Custom { items }, icon_rect);
        icon_node.interactive = false;
        icon_node.focusable = false;
        self.attach_leaf(icon_node);
        // Title.
        self.centered_label(options.title, TypeToken::TitleSm, self.theme.text.primary);
        // Hint.
        self.centered_label(options.hint, TypeToken::Small, self.theme.text.secondary);
        if let Some((action_id, action_label)) = options.action {
            let saved = std::mem::take(&mut self.scope);
            self.primary_button(action_id, action_label);
            self.scope = saved;
        }
        self.scope.pop();
        self.close_frame();
        id
    }

    fn centered_label(&mut self, text: &str, token: TypeToken, color: Color) -> Id {
        let natural = self.natural_line_width(text, token);
        let target_w = self.auto_width(natural);
        let height = self.block_height(text, token, target_w, true, false);
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, natural, |_| height);
        let id = self.auto_id("label");
        let mut node = Node::new(
            id,
            NodeKind::Label {
                text: text.to_owned(),
                token,
                color,
                wrap: true,
                center: true,
            },
            rect,
        );
        node.interactive = false;
        node.focusable = false;
        self.attach_leaf(node);
        id
    }

    /// Custom paint escape hatch: a `width` x `height` logical area painted immediately with a
    /// logical-coordinate [`Painter`] (rects, rounded rectangles, lines, polylines, polygons,
    /// circles, text and clips). The closure runs during the build pass; items are stored in
    /// widget-local coordinates and offset by the widget's final laid-out rectangle when painted,
    /// so custom art follows row flex distribution, scrolling, splitter resizes and modal
    /// centering/scroll.
    pub fn custom(&mut self, width: f32, height: f32, paint: impl FnOnce(&mut Painter<'_>)) -> Id {
        let id = self.auto_id("custom");
        self.emit_custom(id, width, height, paint);
        id
    }

    /// Custom paint area with an explicit id (for hit-test-free app art such as sparklines).
    pub fn custom_with_id(
        &mut self,
        id: impl Into<Id>,
        width: f32,
        height: f32,
        paint: impl FnOnce(&mut Painter<'_>),
    ) -> Id {
        let id = self.scoped(id.into());
        self.emit_custom(id, width, height, paint);
        id
    }

    fn emit_custom(
        &mut self,
        id: Id,
        width: f32,
        height: f32,
        paint: impl FnOnce(&mut Painter<'_>),
    ) {
        let width = width.max(0.0);
        let height = height.max(0.0);
        let rect = self.alloc_leaf(SizeReq::Fixed(width), SizeReq::Fixed(height), width, |_| {
            height
        });
        let mut items = Vec::new();
        {
            // Paint widget-local (origin 0,0); the paint pass offsets the items by the node's
            // final laid-out rectangle so custom art follows flex distribution, scrolling and
            // modal centering/scroll translations.
            let mut painter = Painter::new(
                &mut items,
                0.0,
                0.0,
                rect.w,
                rect.h,
                safe_dpi(self.tree.dpi),
                self.tree.text_scale,
                self.theme,
            );
            paint(&mut painter);
            painter.finish();
        }
        let mut node = Node::new(id, NodeKind::Custom { items }, rect);
        node.interactive = false;
        node.focusable = false;
        self.attach_leaf(node);
    }

    // ----- toasts, menus, context menus, modals -----------------------------------------

    /// Adds a toast to the bottom-right stack (at most three visible, newest on top). Info,
    /// success and warning toasts expire after their dwell time (5 s, or 8 s with an action)
    /// unless hovered; error toasts persist until the application stops building them.
    pub fn toast(&mut self, id: impl Into<Id>, options: ToastOptions<'_>) -> Id {
        let id = self.scoped(id.into());
        let frame = self.state.frame;
        {
            let node_state = self.state.node(id);
            let continuous = node_state.toast.last_built_frame == Some(frame.wrapping_sub(1));
            if !continuous {
                // First appearance, or the same id was reused after the toast was gone: restart.
                node_state.toast.shown_ms = Some(self.tree.now_ms);
                node_state.toast.dismissed = false;
                node_state.toast.hovered = false;
                node_state.toast.last_frame_ms = Some(self.tree.now_ms);
            }
            node_state.toast.last_built_frame = Some(frame);
            if node_state.toast.dismissed {
                return id;
            }
        }
        let bounds = self.tree.bounds;
        let width = self
            .theme
            .sizes
            .toast_width
            .min((bounds.w - 24.0).max(160.0));
        let pad_x = self.theme.spacing.md;
        let pad_y = self.theme.spacing.sm + 2.0;
        let icon_size = 16.0_f32;
        let gap = self.theme.spacing.sm;
        let action = options.action.map(|(id, label)| (id, label.to_owned()));
        let action_w = match &action {
            Some((_, label)) => self.measure(label, TypeToken::BodyStrong).0 + 8.0,
            None => 0.0,
        };
        let text_w = (width - 3.0 - pad_x - icon_size - gap - pad_x - action_w - 8.0).max(40.0);
        let title_h = self.measure(options.title, TypeToken::SmallStrong).1;
        let message_h = self.block_height(options.message, TypeToken::Small, text_w, true, false);
        let content_h = title_h + 2.0 + message_h;
        let height = (content_h.max(icon_size) + 2.0 * pad_y).max(48.0);
        let mut node = Node::new(
            id,
            NodeKind::Toast {
                kind: options.kind,
                title: options.title.to_owned(),
                message: options.message.to_owned(),
                action,
            },
            LRect::new(0.0, 0.0, width, height),
        );
        node.layer = Layer::Overlay;
        node.interactive = false;
        node.focusable = false;
        let idx = self.tree.add_node(node);
        self.tree.toasts.push(idx);
        id
    }

    /// Menu button: a button that opens a popup menu whose [`UiFrame::menu_item`] /
    /// [`UiFrame::menu_item_with`] / [`UiFrame::menu_separator`] children are declared in
    /// `build_items`. The popup opens below the button (or above when there is no room) and
    /// supports mouse, Up/Down, Enter/Space, Home/End and Escape.
    pub fn menu_button(
        &mut self,
        id: impl Into<Id>,
        label: &str,
        build_items: impl FnOnce(&mut UiFrame<'_>),
    ) -> Id {
        let id = self.scoped(id.into());
        let (text_w, _) = self.measure(label, TypeToken::Body);
        let line_h = self
            .theme
            .line_height(TypeToken::Body, self.tree.text_scale);
        let height = self
            .theme
            .sizes
            .control_md
            .max(line_h + 2.0 * self.theme.spacing.xs);
        let pad_x = self.theme.spacing.md;
        let chevron = self.theme.spacing.md;
        let natural_w = (pad_x * 2.0 + text_w + self.theme.spacing.xs + chevron)
            .max(self.theme.sizes.button_min_width);
        let rect = self.alloc_leaf(SizeReq::Auto, SizeReq::Auto, natural_w, |_| height);
        let mut node = Node::new(
            id,
            NodeKind::MenuButton {
                label: label.to_owned(),
            },
            rect,
        );
        node.disabled = self.is_disabled();
        let idx = self.attach_leaf(node);
        self.scope.push(id);
        self.menu_owners.push(idx);
        build_items(self);
        self.menu_owners.pop();
        self.scope.pop();
        id
    }

    /// Menu item with a label and an optional shortcut hint.
    pub fn menu_item(&mut self, id: impl Into<Id>, label: &str, shortcut: Option<&str>) -> Id {
        let options = MenuItemOptions {
            label,
            shortcut,
            enabled: true,
            danger: false,
            checked: None,
            keep_open: false,
        };
        self.menu_item_with(id, options)
    }

    /// Menu item with explicit options (shortcut, enabled, danger, checked).
    pub fn menu_item_with(&mut self, id: impl Into<Id>, options: MenuItemOptions<'_>) -> Id {
        let Some(&owner) = self.menu_owners.last() else {
            return self.scoped(id.into());
        };
        let id = self.scoped(id.into());
        let (label_w, _) = self.measure(options.label, TypeToken::Body);
        let shortcut_w = match options.shortcut {
            Some(text) => self.measure(text, TypeToken::Small).0,
            None => 0.0,
        };
        let width = menu_item_width(label_w, shortcut_w);
        let mut node = Node::new(
            id,
            NodeKind::MenuItem {
                label: Some(options.label.to_owned()),
                shortcut: options.shortcut.map(str::to_owned),
                enabled: options.enabled,
                danger: options.danger,
                checked: options.checked,
                keep_open: options.keep_open,
                width,
            },
            LRect::new(0.0, 0.0, width, self.theme.sizes.menu_row),
        );
        node.layer = Layer::Overlay;
        node.interactive = true;
        node.focusable = false;
        let idx = self.tree.add_node(node);
        self.tree.nodes[owner].menu_items.push(idx);
        id
    }

    /// Horizontal separator inside a menu.
    pub fn menu_separator(&mut self) {
        let Some(&owner) = self.menu_owners.last() else {
            return;
        };
        let mut node = Node::new(
            self.auto_id("menu.sep"),
            NodeKind::MenuItem {
                label: None,
                shortcut: None,
                enabled: false,
                danger: false,
                checked: None,
                keep_open: false,
                width: 0.0,
            },
            LRect::new(0.0, 0.0, 0.0, 9.0),
        );
        node.layer = Layer::Overlay;
        node.interactive = false;
        node.focusable = false;
        let idx = self.tree.add_node(node);
        self.tree.nodes[owner].menu_items.push(idx);
    }

    /// Declares a context menu attached to `id` (no layout footprint). It is shown at the
    /// logical position stored by [`Ui::open_context_menu`](crate::Ui::open_context_menu) when
    /// the toolkit's open popup targets this menu.
    pub fn context_menu(&mut self, id: impl Into<Id>, build_items: impl FnOnce(&mut UiFrame<'_>)) {
        let id = self.scoped(id.into());
        let position = self
            .state
            .node_ref(id)
            .and_then(|state| state.menu_pos)
            .unwrap_or((self.tree.bounds.x, self.tree.bounds.y));
        let mut node = Node::new(
            id,
            NodeKind::ContextMenu,
            LRect::new(position.0, position.1, 0.0, 0.0),
        );
        node.layer = Layer::Overlay;
        node.interactive = false;
        node.focusable = false;
        let idx = self.tree.add_node(node);
        self.scope.push(id);
        self.menu_owners.push(idx);
        build_items(self);
        self.menu_owners.pop();
        self.scope.pop();
    }

    /// Modal dialog with a 520 DIP preferred width. Built as an overlay layer: it renders a
    /// scrim over the app, traps Tab focus, restores focus when closed, closes on Escape, the
    /// close button or a scrim click (unless `dismissible` is false) and emits
    /// [`UiAction::ModalClosed`](crate::UiAction::ModalClosed). The application stops calling
    /// `modal` to remove it.
    pub fn modal(
        &mut self,
        id: impl Into<Id>,
        title: &str,
        build: impl FnOnce(&mut UiFrame<'_>),
    ) -> Id {
        self.modal_with(id, ModalOptions::new(title), build)
    }

    /// Modal dialog with explicit title, width and dismissibility.
    pub fn modal_with(
        &mut self,
        id: impl Into<Id>,
        options: ModalOptions<'_>,
        build: impl FnOnce(&mut UiFrame<'_>),
    ) -> Id {
        let id = self.scoped(id.into());
        let bounds = self.tree.bounds;
        let width = options.width.max(240.0).min((bounds.w - 32.0).max(200.0));
        let sizes = self.theme.sizes;
        let max_h = (bounds.h * sizes.dialog_max_height_fraction).max(140.0);
        let header_h = sizes.dialog_header;
        let pad_x = sizes.dialog_padding_x;
        let x = bounds.x + (bounds.w - width) * 0.5;
        let top_guess = bounds.y + 24.0;
        let pad_top = 12.0_f32;
        let pad_bottom = 12.0_f32;

        let placeholder = ModalData {
            title: options.title.to_owned(),
            dismissible: options.dismissible,
            close_rect: LRect::default(),
            body_clip: LRect::default(),
            content_h: 0.0,
            scroll: 0.0,
            max_scroll: 0.0,
        };
        let mut modal_node = Node::new(
            id,
            NodeKind::Modal(placeholder),
            LRect::new(x, top_guess, width, max_h.min(header_h + 80.0)),
        );
        modal_node.layer = Layer::Overlay;
        modal_node.interactive = false;
        modal_node.focusable = false;
        let modal_idx = self.tree.add_node(modal_node);
        self.tree.modals.push(modal_idx);

        let content_w = (width - 2.0 * pad_x).max(0.0);
        let fill_h = (max_h - header_h - pad_top - pad_bottom).max(0.0);
        self.stack.push(CFrame {
            node: modal_idx,
            kind: CKind::ModalBody,
            attached: false,
            origin_x: x + pad_x,
            origin_y: top_guess + header_h + pad_top,
            content_w,
            pad: Insets::ZERO,
            gap: 8.0,
            fixed_h: None,
            fill_h,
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
        self.scope.push(id);
        build(self);
        self.scope.pop();
        let frame = self.stack.pop();
        let content_h = frame
            .filter(|frame| frame.has_child)
            .map_or(0.0, |frame| (frame.used_main - frame.gap).max(0.0));
        let body_total = pad_top + content_h + pad_bottom;
        let desired_h = header_h + body_total;
        let height = desired_h.min(max_h).max(header_h + 24.0);
        let body_viewport_h = (height - header_h).max(0.0);
        let max_scroll = (body_total - body_viewport_h).max(0.0);
        let offset = {
            let node_state = self.state.node(id);
            node_state.scroll = node_state.scroll.clamp(0.0, max_scroll);
            node_state.scroll
        };
        if offset > 0.0 {
            let children = self.tree.nodes[modal_idx].children.clone();
            for child in children {
                translate_nodes(&mut self.tree.nodes, child, 0.0, -offset);
            }
        }
        let desired_y = bounds.y + ((bounds.h - height) * 0.5).max(16.0);
        let dy = desired_y - top_guess;
        translate_nodes(&mut self.tree.nodes, modal_idx, 0.0, dy);
        let body_clip = LRect::new(x, desired_y + header_h, width, body_viewport_h);
        let close_rect = LRect::new(
            x + width - 12.0 - 28.0,
            desired_y + (header_h - 28.0) * 0.5,
            28.0,
            28.0,
        );
        let children = self.tree.nodes[modal_idx].children.clone();
        for child in children {
            intersect_subtree_clip(&mut self.tree.nodes, child, body_clip);
            set_subtree_layer(&mut self.tree.nodes, child, Layer::Overlay);
        }
        let node = &mut self.tree.nodes[modal_idx];
        node.rect = LRect::new(x, desired_y, width, height);
        node.hit = node.rect;
        node.kind = NodeKind::Modal(ModalData {
            title: options.title.to_owned(),
            dismissible: options.dismissible,
            close_rect,
            body_clip,
            content_h: body_total,
            scroll: offset,
            max_scroll,
        });
        id
    }

    /// Lays out toasts and computes popup geometry; called by `Ui::frame` after the build
    /// closure returns.
    pub(crate) fn finish_frame(&mut self) {
        let bounds = self.tree.bounds;
        let mut y =
            bounds.bottom() - self.theme.sizes.statusbar_height - self.theme.sizes.toast_offset;
        for &idx in &self.tree.toasts {
            let h = self.tree.nodes[idx].rect.h;
            let w = self.tree.nodes[idx].rect.w;
            y -= h;
            let node = &mut self.tree.nodes[idx];
            node.rect.x = bounds.right() - self.theme.sizes.toast_offset - w;
            node.rect.y = y;
            node.hit = node.rect;
            y -= self.theme.spacing.sm;
        }
        if let Some(popup) = self.state.popup.clone() {
            match build_popup_info(self.tree, &popup, self.theme) {
                Some(info) => self.tree.popup = Some(info),
                None => {
                    self.state.popup = None;
                }
            }
        } else {
            self.tree.popup = None;
        }
    }
}

/// Splits `text` into `(slice, bold)` segments for non-overlapping byte `ranges`.
fn highlighted_segments<'a>(text: &'a str, ranges: &[(usize, usize)]) -> Vec<(&'a str, bool)> {
    let mut boundaries = vec![0usize, text.len()];
    for &(start, end) in ranges {
        if start <= end
            && end <= text.len()
            && text.is_char_boundary(start)
            && text.is_char_boundary(end)
        {
            boundaries.push(start);
            boundaries.push(end);
        }
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    let mut segments = Vec::new();
    for pair in boundaries.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start >= end {
            continue;
        }
        let bold = ranges
            .iter()
            .any(|&(r_start, r_end)| r_start <= start && end <= r_end && r_start < r_end);
        segments.push((&text[start..end], bold));
    }
    if segments.is_empty() && !text.is_empty() {
        segments.push((text, false));
    }
    segments
}
fn clamp_f32(value: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        min
    }
}

#[cfg(test)]
mod highlighted_tests {
    use super::highlighted_segments;

    #[test]
    fn splits_on_char_boundaries_and_ignores_invalid_ranges() {
        let text = "BTC / USDT";
        assert_eq!(
            highlighted_segments(text, &[(0, 3), (6, 10), (99, 101), (4, 2)]),
            vec![("BTC", true), (" / ", false), ("USDT", true)]
        );
        assert_eq!(highlighted_segments(text, &[]), vec![(text, false)]);
        assert_eq!(
            highlighted_segments("₿USD", &[(0, 3)]),
            vec![("₿", true), ("USD", false)]
        );
    }
}
