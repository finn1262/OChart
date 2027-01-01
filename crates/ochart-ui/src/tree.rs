//! Per-frame element tree: element kinds, layout results, transient interaction flags and
//! popup geometry helpers.
//!
//! The tree is rebuilt every frame by [`UiFrame`](crate::UiFrame) (pass 1: build + eager
//! logical layout), then used read-only by input routing (pass 2) and painting / semantics
//! emission (pass 3). Persistent state lives in [`UiState`](crate::state::UiState).

use std::collections::HashMap;

use ochart_render::{Color, DisplayItem};

use crate::geom::{Insets, LRect};
use crate::id::Id;
use crate::painter::BuiltinIcon;
use crate::state::PopupKind;
use crate::theme::{StatusKind, Theme, TypeToken};

/// Id of the implicit root element.
pub(crate) const ROOT_ID: Id = Id::from_raw(0x4f43_4854_524f_4f54);

/// Split axis: `Horizontal` places panes side by side (first left, second right).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Orientation {
    /// Side by side along x.
    Horizontal,
    /// Stacked along y.
    Vertical,
}

/// Visual variant of a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ButtonVariant {
    /// Default neutral button.
    Default,
    /// Primary accent button.
    Primary,
    /// Destructive danger button.
    Danger,
    /// Flat inline text button: transparent at rest, subtle fill on hover/press.
    Ghost,
}

/// Layout phase a node belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layer {
    /// Regular application content.
    Base,
    /// Overlay content (modals, toasts, menu popup items, context menus).
    Overlay,
}

/// One realized row of a virtual list.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RowEntry {
    /// Item index.
    pub index: usize,
    /// Arena index of the realized row container node.
    pub node: usize,
}

/// Virtual list data computed during build.
#[derive(Clone, Debug)]
pub(crate) struct VirtualListData {
    /// Fixed row height.
    pub row_height: f32,
    /// Total item count.
    pub item_count: usize,
    /// Realized rows in ascending item order.
    pub rows: Vec<RowEntry>,
    /// Total content height (`item_count * row_height`).
    pub content_h: f32,
    /// Viewport height.
    pub viewport_h: f32,
}

/// Scroll container data computed after layout.
#[derive(Clone, Debug, Default)]
pub(crate) struct ScrollData {
    /// Total content height (children extent plus padding).
    pub content_h: f32,
    /// Viewport height.
    pub viewport_h: f32,
}

/// Splitter data computed during build.
#[derive(Clone, Debug)]
pub(crate) struct SplitData {
    /// Split axis.
    pub orientation: Orientation,
    /// Current logical size of the first pane along the split axis.
    pub size: f32,
    /// Minimum allowed size.
    pub min: f32,
    /// Maximum allowed size.
    pub max: f32,
    /// Visual handle rectangle.
    pub handle_rect: LRect,
    /// Size restored by Enter.
    pub default_size: f32,
}

/// Modal dialog data computed during build.
#[derive(Clone, Debug)]
pub(crate) struct ModalData {
    /// Header title.
    pub title: String,
    /// Whether Escape, the close button and scrim clicks close the dialog.
    pub dismissible: bool,
    /// Close button rectangle.
    pub close_rect: LRect,
    /// Clipping rectangle of the scrollable body.
    pub body_clip: LRect,
    /// Total body content height (before clamping).
    pub content_h: f32,
    /// Current body scroll offset in logical pixels.
    pub scroll: f32,
    /// Maximum body scroll offset.
    pub max_scroll: f32,
}

/// A frame style for generic framed containers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameStyle {
    /// Background fill.
    pub fill: Option<Color>,
    /// Border `(width, color)` drawn inside the frame bounds.
    pub border: Option<(f32, Color)>,
    /// Corner radius.
    pub radius: f32,
    /// Inner padding.
    pub padding: Insets,
    /// Gap between children along the main axis.
    pub gap: f32,
}

impl Default for FrameStyle {
    fn default() -> Self {
        Self {
            fill: None,
            border: None,
            radius: 0.0,
            padding: Insets::ZERO,
            gap: 8.0,
        }
    }
}

impl FrameStyle {
    /// Empty style with 8 DIP gaps.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the background fill.
    pub fn fill(mut self, color: Color) -> Self {
        self.fill = Some(color);
        self
    }

    /// Sets the border.
    pub fn border(mut self, width: f32, color: Color) -> Self {
        self.border = Some((width, color));
        self
    }

    /// Sets the corner radius.
    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    /// Sets the padding.
    pub fn padding(mut self, padding: Insets) -> Self {
        self.padding = padding;
        self
    }

    /// Sets the vertical gap between children.
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }
}

/// Element-specific data. Elements are plain data built fresh every frame.
#[derive(Debug)]
pub(crate) enum NodeKind {
    Root,
    Stack,
    Column,
    Row,
    Grid,
    Frame {
        style: FrameStyle,
    },
    Toolbar {
        surface: bool,
    },
    StatusBar {
        surface: bool,
    },
    ScrollArea(ScrollData),
    VirtualList(VirtualListData),
    Split(SplitData),
    Spacer {
        flex: bool,
    },
    Label {
        text: String,
        token: TypeToken,
        color: Color,
        wrap: bool,
        center: bool,
    },
    Badge {
        label: String,
        fg: Color,
        bg: Color,
        border: Color,
    },
    Button {
        label: String,
        variant: ButtonVariant,
        icon: Option<BuiltinIcon>,
    },
    IconButton {
        icon: BuiltinIcon,
        name: String,
        /// Painted with the accent tint and icon colour (for toggled-on toolbar buttons).
        active: bool,
    },
    Checkbox {
        label: String,
        checked: bool,
    },
    Toggle {
        label: String,
        on: bool,
    },
    RadioGroup {
        options: Vec<String>,
        selected: usize,
    },
    Tabs {
        tabs: Vec<String>,
        selected: usize,
        /// Vertical tab list when true (rows stacked down the left); horizontal strip otherwise.
        vertical: bool,
    },
    Swatch {
        color: Color,
        name: String,
        selected: bool,
    },
    TextInput {
        placeholder: String,
        label: Option<String>,
    },
    NumericInput {
        label: Option<String>,
        min: f64,
        max: f64,
        step: f64,
        decimals: usize,
        value: f64,
    },
    Dropdown {
        options: Vec<String>,
        selected: usize,
        label: Option<String>,
        natural_w: f32,
        /// Option indices that are disabled (dimmed, skipped by activation and navigation).
        disabled: Vec<usize>,
    },
    Slider {
        min: f32,
        max: f32,
        step: f32,
        value: f32,
        show_value: bool,
        label: Option<String>,
        /// Absolute logical track rectangle.
        track: LRect,
    },
    Progress {
        fraction: f32,
        label: Option<String>,
    },
    Spinner {
        label: Option<String>,
    },
    Custom {
        items: Vec<DisplayItem>,
    },
    Tooltip {
        text: String,
    },
    Modal(ModalData),
    Toast {
        kind: StatusKind,
        title: String,
        message: String,
        action: Option<(Id, String)>,
    },
    MenuButton {
        label: String,
    },
    MenuItem {
        label: Option<String>,
        shortcut: Option<String>,
        enabled: bool,
        danger: bool,
        checked: Option<bool>,
        keep_open: bool,
        width: f32,
    },
    ContextMenu,
}

impl NodeKind {
    /// True when the element can receive keyboard focus (one Tab stop).
    pub fn is_focusable(&self) -> bool {
        matches!(
            self,
            Self::Button { .. }
                | Self::IconButton { .. }
                | Self::Checkbox { .. }
                | Self::Toggle { .. }
                | Self::RadioGroup { .. }
                | Self::Tabs { .. }
                | Self::Swatch { .. }
                | Self::TextInput { .. }
                | Self::NumericInput { .. }
                | Self::Dropdown { .. }
                | Self::Slider { .. }
                | Self::VirtualList(_)
                | Self::Split(_)
                | Self::MenuButton { .. }
        )
    }

    /// True when the element participates in pointer hit-testing.
    pub fn is_interactive(&self) -> bool {
        self.is_focusable() || matches!(self, Self::ScrollArea(_))
    }
}

/// One element in the per-frame tree.
#[derive(Debug)]
pub(crate) struct Node {
    /// Stable widget id.
    pub id: Id,
    /// Element data.
    pub kind: NodeKind,
    /// Absolute logical rectangle.
    pub rect: LRect,
    /// Pointer hit rectangle (absolute logical); usually equals `rect`.
    pub hit: LRect,
    /// Absolute clip rectangle inherited from scroll ancestors.
    pub clip: Option<LRect>,
    /// Parent arena index.
    pub parent: Option<usize>,
    /// Child arena indices in paint order.
    pub children: Vec<usize>,
    /// Menu item nodes belonging to a menu button or context menu (kept out of `children`).
    pub menu_items: Vec<usize>,
    /// Disabled through a `with_enabled(false, ..)` scope.
    pub disabled: bool,
    /// Participates in pointer hit-testing.
    pub interactive: bool,
    /// Focusable by Tab.
    pub focusable: bool,
    /// Layout layer.
    pub layer: Layer,
    /// Pointer is over this node this frame.
    pub hovered: bool,
    /// This node has keyboard focus this frame.
    pub focused: bool,
    /// Focus should draw the visible dual ring.
    pub focus_visible: bool,
    /// Item index for realized virtual list row containers.
    pub row_index: Option<usize>,
}

impl Node {
    /// Creates a node with interaction flags derived from `kind`.
    pub fn new(id: Id, kind: NodeKind, rect: LRect) -> Self {
        let interactive = kind.is_interactive();
        let focusable = kind.is_focusable();
        Self {
            id,
            kind,
            rect,
            hit: rect,
            clip: None,
            parent: None,
            children: Vec::new(),
            menu_items: Vec::new(),
            disabled: false,
            interactive,
            focusable,
            layer: Layer::Base,
            hovered: false,
            focused: false,
            focus_visible: false,
            row_index: None,
        }
    }

    /// Visible rectangle: the node's own rectangle intersected with its clip.
    pub fn visible_rect(&self) -> Option<LRect> {
        match self.clip {
            Some(clip) => self.rect.intersect(&clip),
            None => {
                if self.rect.is_empty() {
                    None
                } else {
                    Some(self.rect)
                }
            }
        }
    }

    /// True when a logical point is inside the node's hit rectangle and clip.
    pub fn hit_contains(&self, x: f32, y: f32) -> bool {
        if !self.hit.contains(x, y) {
            return false;
        }
        match self.clip {
            Some(clip) => clip.contains(x, y),
            None => true,
        }
    }
}

/// One selectable entry of an open popup.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PopupItem {
    /// Arena index of the menu item node (menus); `None` for dropdown options.
    pub node: Option<usize>,
    /// Option index (dropdown) or selectable item ordinal (menu).
    pub index: usize,
    /// Absolute logical row rectangle.
    pub rect: LRect,
    /// Enabled state (disabled items are skipped by keyboard navigation).
    pub enabled: bool,
}

/// Geometry of the open dropdown or menu popup computed after layout.
#[derive(Clone, Debug)]
pub(crate) struct PopupInfo {
    /// Arena index of the owner (dropdown, menu button or context menu).
    pub owner: usize,
    /// Id of the owner.
    pub owner_id: Id,
    /// Popup kind.
    pub kind: PopupKind,
    /// Popup panel rectangle.
    pub rect: LRect,
    /// Selectable items (dropdown options or enabled/disabled menu items, without separators).
    pub items: Vec<PopupItem>,
    /// Total number of selectable entries in the popup (all dropdown options even when only a
    /// window of them is listed in `items`; non-separator menu items for menus).
    pub option_count: usize,
}

/// Everything computed for one frame.
#[derive(Debug)]
pub(crate) struct FrameData {
    /// Arena of elements.
    pub nodes: Vec<Node>,
    /// Arena index of the root stack.
    pub root: usize,
    /// Modal dialog nodes in open order.
    pub modals: Vec<usize>,
    /// Toast nodes in call order.
    pub toasts: Vec<usize>,
    /// Tooltip wrapper nodes.
    pub tooltips: Vec<usize>,
    /// Open popup geometry.
    pub popup: Option<PopupInfo>,
    /// Window bounds in logical pixels.
    pub bounds: LRect,
    /// DPI scale factor.
    pub dpi: f32,
    /// Text scale factor (Windows text scaling).
    pub text_scale: f32,
    /// Frame time in milliseconds.
    pub now_ms: i64,
    /// Cache of measured single-line text sizes (logical).
    pub cache: HashMap<(u8, String), (f32, f32)>,
}

/// True when `focus` is the id of `ancestor` or of any node in its subtree.
pub(crate) fn focused_in_subtree(frame: &FrameData, focus: Option<Id>, ancestor: usize) -> bool {
    let Some(focus) = focus else {
        return false;
    };
    (0..frame.nodes.len()).any(|idx| {
        frame.nodes[idx].id == focus
            && (idx == ancestor || {
                let mut cursor = idx;
                let mut found = false;
                while let Some(parent) = frame.nodes[cursor].parent {
                    if parent == ancestor {
                        found = true;
                        break;
                    }
                    cursor = parent;
                }
                found
            })
    })
}

/// Translates a node and every descendant in a node slice by `(dx, dy)`.
pub(crate) fn translate_nodes(nodes: &mut [Node], index: usize, dx: f32, dy: f32) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    let children = nodes[index].children.clone();
    let node = &mut nodes[index];
    node.rect = node.rect.translated(dx, dy);
    node.hit = node.hit.translated(dx, dy);
    // The slider keeps its absolute track rectangle inside the node kind; layout compaction,
    // modal centering and modal body scrolling move the node, so the track must follow.
    if let NodeKind::Slider { track, .. } = &mut node.kind {
        *track = track.translated(dx, dy);
    }
    // Clips move with the node too (clipped lists/scroll areas inside centred modals or
    // scrolled modal bodies).
    if let Some(clip) = node.clip {
        node.clip = Some(clip.translated(dx, dy));
    }
    for child in children {
        translate_nodes(nodes, child, dx, dy);
    }
}

/// Recursively assigns `layer` to a node and every descendant.
pub(crate) fn set_subtree_layer(nodes: &mut [Node], index: usize, layer: Layer) {
    nodes[index].layer = layer;
    let children = nodes[index].children.clone();
    for child in children {
        set_subtree_layer(nodes, child, layer);
    }
}

/// Recursively intersects the clip rectangle of a subtree with `clip`.
pub(crate) fn intersect_subtree_clip(nodes: &mut [Node], index: usize, clip: LRect) {
    let children = nodes[index].children.clone();
    {
        let node = &mut nodes[index];
        node.clip = Some(match node.clip {
            Some(existing) => existing
                .intersect(&clip)
                .unwrap_or(LRect::new(clip.x, clip.y, 0.0, 0.0)),
            None => clip,
        });
    }
    for child in children {
        intersect_subtree_clip(nodes, child, clip);
    }
}

impl FrameData {
    /// Creates a frame with a root stack covering `bounds`.
    pub fn new(bounds: LRect, dpi: f32, text_scale: f32, now_ms: i64) -> Self {
        let bounds = bounds.sanitized();
        let mut root = Node::new(ROOT_ID, NodeKind::Root, bounds);
        root.interactive = false;
        root.focusable = false;
        Self {
            nodes: vec![root],
            root: 0,
            modals: Vec::new(),
            toasts: Vec::new(),
            tooltips: Vec::new(),
            popup: None,
            bounds,
            dpi,
            text_scale,
            now_ms,
            cache: HashMap::new(),
        }
    }

    /// Adds a node to the arena and returns its index.
    pub fn add_node(&mut self, node: Node) -> usize {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    /// Collects focusable, enabled nodes in depth-first pre-order under `start`.
    pub fn focus_order(&self, start: usize, include_start: bool, layer: Layer) -> Vec<usize> {
        let mut out = Vec::new();
        self.collect_focus(start, include_start, layer, &mut out);
        out
    }

    fn collect_focus(&self, index: usize, include: bool, layer: Layer, out: &mut Vec<usize>) {
        let node = &self.nodes[index];
        if include && node.focusable && !node.disabled && node.layer == layer {
            out.push(index);
        }
        for &child in &node.children {
            self.collect_focus(child, true, layer, out);
        }
    }
}

/// Computes popup geometry for the open popup described by `popup` against `frame`.
pub(crate) fn build_popup_info(
    frame: &mut FrameData,
    popup: &crate::state::PopupState,
    theme: &Theme,
) -> Option<PopupInfo> {
    let owner = frame.nodes.iter().position(|node| {
        node.id == popup.owner && (!matches!(node.kind, NodeKind::MenuItem { .. }))
    })?;
    match popup.kind {
        PopupKind::Dropdown => build_dropdown_popup(frame, owner, popup.highlight, theme),
        PopupKind::Menu => build_menu_popup(frame, owner, popup.highlight, theme),
    }
}

fn build_dropdown_popup(
    frame: &mut FrameData,
    owner: usize,
    highlight: usize,
    theme: &Theme,
) -> Option<PopupInfo> {
    let (anchor, count, owner_id, natural_w, disabled) = {
        let node = &frame.nodes[owner];
        match &node.kind {
            NodeKind::Dropdown {
                options,
                natural_w,
                disabled,
                ..
            } => (
                node.rect,
                options.len(),
                node.id,
                *natural_w,
                disabled.clone(),
            ),
            _ => return None,
        }
    };
    if count == 0 {
        return None;
    }
    let bounds = frame.bounds;
    let pad = 4.0;
    let gap = 2.0;
    let row_h = theme.sizes.menu_row;
    let width = anchor.w.max(natural_w + 24.0).max(96.0).min(bounds.w);
    let max_visible = (((bounds.h - 16.0 - 2.0 * pad) / row_h).floor() as usize).max(1);
    let visible = count.min(max_visible);
    let mut start = 0usize;
    if visible < count {
        let clamped_highlight = highlight.min(count - 1);
        start = clamped_highlight
            .saturating_sub(visible - 1)
            .min(count - visible);
    }
    let height = (visible as f32) * row_h + 2.0 * pad;
    let x = anchor.x.min(bounds.right() - width).max(bounds.x);
    let mut y = anchor.bottom() + gap;
    if y + height > bounds.bottom() {
        y = (anchor.y - gap - height).max(bounds.y);
    }
    let rect = LRect::new(x, y, width, height);
    let mut items = Vec::with_capacity(visible);
    for offset in 0..visible {
        let index = start + offset;
        let item_rect = LRect::new(
            x + pad,
            y + pad + (offset as f32) * row_h,
            width - 2.0 * pad,
            row_h,
        );
        items.push(PopupItem {
            node: None,
            index,
            rect: item_rect,
            enabled: !disabled.contains(&index),
        });
    }
    Some(PopupInfo {
        owner,
        owner_id,
        kind: PopupKind::Dropdown,
        rect,
        items,
        option_count: count,
    })
}

fn build_menu_popup(
    frame: &mut FrameData,
    owner: usize,
    _highlight: usize,
    theme: &Theme,
) -> Option<PopupInfo> {
    let (anchor, item_nodes, owner_id, is_button) = {
        let node = &frame.nodes[owner];
        let is_button = matches!(node.kind, NodeKind::MenuButton { .. });
        (node.rect, node.menu_items.clone(), node.id, is_button)
    };
    if item_nodes.is_empty() {
        return None;
    }
    let bounds = frame.bounds;
    let row_h = theme.sizes.menu_row;
    let pad = theme.sizes.menu_padding;
    let separator_h = 9.0;
    let content_w = item_nodes
        .iter()
        .filter_map(|&idx| match &frame.nodes[idx].kind {
            NodeKind::MenuItem {
                width,
                label: Some(_),
                ..
            } => Some(*width),
            _ => None,
        })
        .fold(0.0_f32, f32::max);
    let min_w = if is_button {
        anchor.w.max(200.0)
    } else {
        176.0
    };
    let width = content_w.max(min_w).min(bounds.w);
    let mut total_h = 2.0 * pad;
    for &idx in &item_nodes {
        if let NodeKind::MenuItem { label, .. } = &frame.nodes[idx].kind {
            total_h += if label.is_some() { row_h } else { separator_h };
        }
    }
    let (x, y) = if is_button {
        let x = anchor.x.min(bounds.right() - width).max(bounds.x);
        let mut y = anchor.bottom() + 2.0;
        if y + total_h > bounds.bottom() {
            y = (anchor.y - 2.0 - total_h).max(bounds.y);
        }
        (x, y)
    } else {
        // Context menu: anchor.rect holds the stored logical popup position.
        let x = anchor.x.min(bounds.right() - width).max(bounds.x);
        let y = anchor.y.min(bounds.bottom() - total_h).max(bounds.y);
        (x, y)
    };
    let rect = LRect::new(x, y, width, total_h);
    let mut items = Vec::new();
    let mut selectable = 0usize;
    let mut cursor_y = y + pad;
    for &idx in &item_nodes {
        let (is_separator, enabled) = match &frame.nodes[idx].kind {
            NodeKind::MenuItem { label, enabled, .. } => (label.is_none(), *enabled),
            _ => (true, false),
        };
        let h = if is_separator { separator_h } else { row_h };
        let item_rect = LRect::new(x + pad, cursor_y, width - 2.0 * pad, h);
        frame.nodes[idx].rect = item_rect;
        frame.nodes[idx].hit = item_rect;
        if !is_separator {
            items.push(PopupItem {
                node: Some(idx),
                index: selectable,
                rect: item_rect,
                enabled,
            });
            selectable += 1;
        }
        cursor_y += h;
    }
    Some(PopupInfo {
        owner,
        owner_id,
        kind: PopupKind::Menu,
        rect,
        items,
        option_count: selectable,
    })
}

/// Natural width of a menu item row from measured label and shortcut widths.
pub(crate) fn menu_item_width(label_w: f32, shortcut_w: f32) -> f32 {
    let left_pad = 10.0;
    let icon_col = 18.0;
    let shortcut_col = if shortcut_w > 0.0 {
        shortcut_w + 16.0
    } else {
        0.0
    };
    // The painter starts labels at `rect.x + 26` inside the padded item rect and reserves a
    // 10 DIP right gap; shortcut-less items need 8 DIP more so long labels never ellipsize.
    let right_pad = if shortcut_w > 0.0 { 10.0 } else { 18.0 };
    left_pad + icon_col + label_w + shortcut_col + right_pad
}

/// Hit rectangle of a toast's action button.
pub(crate) fn toast_action_rect(rect: LRect, label_w: f32) -> LRect {
    let right = rect.right() - 12.0;
    LRect::new(right - label_w - 8.0, rect.y, label_w + 16.0, rect.h)
}

/// Computed geometry of the command palette overlay.
#[derive(Clone, Debug)]
pub(crate) struct PaletteLayout {
    /// Outer panel rectangle.
    pub panel: LRect,
    /// Search input row.
    pub input: LRect,
    /// Section header row ("COMMANDS").
    pub section: LRect,
    /// Results list area.
    pub results: LRect,
    /// Footer row with key hints and result count.
    pub footer: LRect,
    /// Row height of result rows.
    pub row_h: f32,
    /// Number of rows drawn (1 for the empty state).
    pub visible_rows: usize,
    /// First result index shown.
    pub window_start: usize,
    /// True when there are no results.
    pub empty: bool,
}

impl PaletteLayout {
    /// Rectangle of the visible result row at offset `slot` (0-based within the window).
    pub fn row_rect(&self, slot: usize) -> LRect {
        let h = if self.empty { 72.0 } else { self.row_h };
        LRect::new(
            self.results.x,
            self.results.y + (slot as f32) * h,
            self.results.w,
            h,
        )
    }
}

/// Computes the command palette geometry for `bounds`.
pub(crate) fn palette_layout(
    bounds: LRect,
    theme: &Theme,
    count: usize,
    selected: usize,
) -> PaletteLayout {
    let avail_w = (bounds.w - 48.0).max(320.0);
    let width = theme.sizes.palette_width.min(avail_w).min(bounds.w);
    let x = bounds.x + ((bounds.w - width) * 0.5).max(0.0);
    let top = (bounds.h * 0.12).clamp(16.0, 120.0);
    let y = bounds.y + top;
    let input_h = theme.sizes.palette_input_row;
    let section_h = theme.sizes.palette_section_header;
    let row_h = theme.sizes.palette_row;
    let footer_h = theme.sizes.palette_footer;
    let empty = count == 0;
    let max_rows = (((theme.sizes.palette_max_height - input_h - section_h - footer_h) / row_h)
        .floor()
        .max(1.0) as usize)
        .min(8);
    let visible_rows = if empty { 1 } else { count.min(max_rows) };
    let window_start = if count > visible_rows {
        selected
            .saturating_sub(visible_rows - 1)
            .min(count - visible_rows)
    } else {
        0
    };
    let rows_h = if empty {
        72.0
    } else {
        (visible_rows as f32) * row_h
    };
    let height = input_h + section_h + rows_h + footer_h;
    let panel = LRect::new(x, y, width, height);
    let input = LRect::new(x, y, width, input_h);
    let section = LRect::new(x, y + input_h, width, section_h);
    let results = LRect::new(x, y + input_h + section_h, width, rows_h);
    let footer = LRect::new(x, y + input_h + section_h + rows_h, width, footer_h);
    PaletteLayout {
        panel,
        input,
        section,
        results,
        footer,
        row_h,
        visible_rows,
        window_start,
        empty,
    }
}
