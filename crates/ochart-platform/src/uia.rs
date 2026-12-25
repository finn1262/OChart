//! UI Automation contract: an OS-agnostic, flat semantic tree that platform backends project
//! onto the native accessibility API.
//!
//! `ochart-ui` produces a nested semantics tree; the composition root flattens it into a
//! [`UiaTree`] of [`UiaNode`]s (parent links by id, document order preserved) and hands it to the
//! platform UI Automation bridge. Nothing in this module performs OS calls or mentions Win32/COM
//! types.
//!
//! Coordinates in [`UiaRect`] are physical pixels relative to the window's client area, the same
//! space `ochart-ui` reports semantics bounds in. The Windows backend converts them to physical
//! screen coordinates when a UI Automation client asks for `BoundingRectangle`.

use std::collections::HashSet;
use std::fmt;

/// Control role of a UI Automation node.
///
/// Backends map each role onto their native control type (for example Windows UI Automation
/// control type ids). The set mirrors the roles produced by the `ochart-ui` semantics tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UiaRole {
    /// Top-level window or modal overlay surface.
    Window,
    /// Generic grouping container.
    Group,
    /// Push button, including icon buttons.
    Button,
    /// Editable single-line text field (also numeric inputs).
    TextInput,
    /// One tab inside a tab list.
    Tab,
    /// Tab strip container.
    TabList,
    /// Selectable list container.
    List,
    /// One row or option inside a list.
    ListItem,
    /// Checkbox or on/off switch.
    CheckBox,
    /// Slider or range control.
    Slider,
    /// Dropdown / select control.
    ComboBox,
    /// Modal dialog.
    Dialog,
    /// Heading text.
    Heading,
    /// Read-only text label.
    Text,
    /// One option inside a radio group.
    RadioButton,
    /// Toolbar container.
    ToolBar,
    /// Status strip container.
    StatusBar,
    /// Progress indicator or spinner.
    ProgressBar,
    /// Splitter handle.
    Splitter,
    /// Popup menu container.
    Menu,
    /// One menu item.
    MenuItem,
    /// Chart pane surface.
    Pane,
    /// Tooltip popup.
    ToolTip,
}

impl UiaRole {
    /// Stable human-readable role name for diagnostics and documentation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Window => "Window",
            Self::Group => "Group",
            Self::Button => "Button",
            Self::TextInput => "TextInput",
            Self::Tab => "Tab",
            Self::TabList => "TabList",
            Self::List => "List",
            Self::ListItem => "ListItem",
            Self::CheckBox => "CheckBox",
            Self::Slider => "Slider",
            Self::ComboBox => "ComboBox",
            Self::Dialog => "Dialog",
            Self::Heading => "Heading",
            Self::Text => "Text",
            Self::RadioButton => "RadioButton",
            Self::ToolBar => "ToolBar",
            Self::StatusBar => "StatusBar",
            Self::ProgressBar => "ProgressBar",
            Self::Splitter => "Splitter",
            Self::Menu => "Menu",
            Self::MenuItem => "MenuItem",
            Self::Pane => "Pane",
            Self::ToolTip => "ToolTip",
        }
    }
}

/// Bounds of a node in physical client pixels: `(x, y)` is the top-left corner and `width` /
/// `height` are non-negative.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct UiaRect {
    /// Left edge relative to the client area, physical pixels.
    pub x: f32,
    /// Top edge relative to the client area, physical pixels.
    pub y: f32,
    /// Width in physical pixels; zero or negative means empty (fully clipped).
    pub width: f32,
    /// Height in physical pixels; zero or negative means empty (fully clipped).
    pub height: f32,
}

impl UiaRect {
    /// Creates empty bounds at the origin.
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// True when every component is finite and the size is not negative.
    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width >= 0.0
            && self.height >= 0.0
    }

    /// True when the rectangle has zero (or, for unvalidated input, negative) area.
    pub fn is_empty(self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    /// True when `(x, y)` lies inside the half-open rectangle `[x, x + width) x [y, y + height)`.
    pub fn contains(self, x: f32, y: f32) -> bool {
        !self.is_empty()
            && x >= self.x
            && y >= self.y
            && x < self.x + self.width
            && y < self.y + self.height
    }
}

/// An action a node advertises, or an action request produced by a UI Automation pattern call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum UiaAction {
    /// Default action of the control (Windows `Invoke` pattern).
    Invoke,
    /// Toggle a checkbox or switch (Windows `Toggle` pattern).
    Toggle,
    /// Select the item in its single-selection container (Windows `SelectionItem` pattern).
    Select,
    /// Replace the text value of an editable field or combo box (Windows `Value` pattern).
    /// A node advertises this action to make its value editable; the new text travels in
    /// [`UiaActionRequest::value`].
    SetValue,
    /// Move keyboard focus to the node. The Windows provider emits this request from
    /// `IRawElementProviderFragment::SetFocus`; listing it in [`UiaNode::actions`] does not
    /// enable a UIA pattern.
    Focus,
}

impl UiaAction {
    /// Stable human-readable action name for diagnostics and documentation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Invoke => "Invoke",
            Self::Toggle => "Toggle",
            Self::Select => "Select",
            Self::SetValue => "SetValue",
            Self::Focus => "Focus",
        }
    }
}

/// One node of a [`UiaTree`].
#[derive(Clone, Debug, PartialEq)]
pub struct UiaNode {
    /// Stable identifier, unique within the tree (for example a widget `Id::raw()`).
    pub id: u64,
    /// Parent node id; `None` only for the single root node.
    pub parent: Option<u64>,
    /// Control role.
    pub role: UiaRole,
    /// Accessible name (label, text content or icon name).
    pub name: String,
    /// Accessible value (text field contents, selected option, current readout).
    pub value: Option<String>,
    /// Help text or full description (shortcut, tooltip detail, validation message).
    pub description: Option<String>,
    /// Bounds in physical client pixels; empty when fully clipped or offscreen.
    pub bounds: UiaRect,
    /// Whether the control accepts input. Disabled controls are not focusable and pattern calls
    /// fail with `UIA_E_ELEMENTNOTENABLED`.
    pub enabled: bool,
    /// Whether the control can receive keyboard focus.
    pub focusable: bool,
    /// Whether the control currently holds keyboard focus. Must agree with [`UiaTree::focused`].
    pub focused: bool,
    /// Checkbox or toggle state; `Some(true)` checked, `Some(false)` unchecked, `None`
    /// indeterminate / not a toggle.
    pub checked: Option<bool>,
    /// Selection state inside a list or tab strip.
    pub selected: Option<bool>,
    /// Advertised actions. A node with `Invoke` exposes the Invoke pattern, `Toggle` the Toggle
    /// pattern, `Select` the SelectionItem pattern and `SetValue` makes the Value pattern
    /// writable; the Value pattern is also exposed read-only for [`UiaRole::TextInput`] and
    /// [`UiaRole::ComboBox`] nodes.
    pub actions: Vec<UiaAction>,
}

impl UiaNode {
    /// Creates an enabled, non-focusable node with no value, description or actions.
    pub fn new(
        id: u64,
        parent: Option<u64>,
        role: UiaRole,
        name: impl Into<String>,
        bounds: UiaRect,
    ) -> Self {
        Self {
            id,
            parent,
            role,
            name: name.into(),
            value: None,
            description: None,
            bounds,
            enabled: true,
            focusable: false,
            focused: false,
            checked: None,
            selected: None,
            actions: Vec::new(),
        }
    }

    /// Sets [`UiaNode::value`].
    pub fn with_value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// Sets [`UiaNode::description`].
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Replaces [`UiaNode::bounds`].
    pub fn with_bounds(mut self, bounds: UiaRect) -> Self {
        self.bounds = bounds;
        self
    }

    /// Sets [`UiaNode::enabled`].
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Sets [`UiaNode::focusable`].
    pub fn with_focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    /// Sets [`UiaNode::focused`].
    pub fn with_focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// Sets [`UiaNode::checked`].
    pub fn with_checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    /// Sets [`UiaNode::selected`].
    pub fn with_selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }

    /// Appends one advertised action.
    pub fn with_action(mut self, action: UiaAction) -> Self {
        self.actions.push(action);
        self
    }

    /// Appends several advertised actions in order.
    pub fn with_actions(mut self, actions: &[UiaAction]) -> Self {
        self.actions.extend_from_slice(actions);
        self
    }

    /// True when `action` is listed in [`UiaNode::actions`].
    pub fn supports(&self, action: UiaAction) -> bool {
        self.actions.contains(&action)
    }

    /// Whether the Invoke pattern is exposed.
    pub fn supports_invoke(&self) -> bool {
        self.supports(UiaAction::Invoke)
    }

    /// Whether the Toggle pattern is exposed.
    pub fn supports_toggle(&self) -> bool {
        self.supports(UiaAction::Toggle)
    }

    /// Whether the Value pattern is exposed (text inputs and combo boxes always expose it;
    /// other roles opt in with [`UiaAction::SetValue`]).
    pub fn supports_value(&self) -> bool {
        matches!(self.role, UiaRole::TextInput | UiaRole::ComboBox)
            || self.supports(UiaAction::SetValue)
    }

    /// Whether a Value pattern call can change the value: the node is enabled and advertises
    /// [`UiaAction::SetValue`].
    pub fn value_is_read_only(&self) -> bool {
        !(self.enabled && self.supports(UiaAction::SetValue))
    }

    /// Whether the SelectionItem pattern is exposed.
    pub fn supports_selection_item(&self) -> bool {
        self.supports(UiaAction::Select)
    }

    /// Current value text used by the Value pattern (empty string when [`UiaNode::value`] is
    /// `None`).
    pub fn value_text(&self) -> &str {
        self.value.as_deref().unwrap_or("")
    }
}

/// A COM/UI Automation pattern call translated into a plain request for the application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiaActionRequest {
    /// Node whose pattern was called.
    pub node_id: u64,
    /// Requested action.
    pub action: UiaAction,
    /// New text for [`UiaAction::SetValue`]; `None` for every other action.
    pub value: Option<String>,
}

impl UiaActionRequest {
    /// Creates a request without a payload.
    pub fn new(node_id: u64, action: UiaAction) -> Self {
        Self {
            node_id,
            action,
            value: None,
        }
    }

    /// Creates a [`UiaAction::SetValue`] request carrying the new text.
    pub fn set_value(node_id: u64, value: impl Into<String>) -> Self {
        Self {
            node_id,
            action: UiaAction::SetValue,
            value: Some(value.into()),
        }
    }

    /// Creates a [`UiaAction::Focus`] request (from `IRawElementProviderFragment::SetFocus`).
    pub fn focus(node_id: u64) -> Self {
        Self::new(node_id, UiaAction::Focus)
    }
}

/// Reason a [`UiaTree`] failed validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiaTreeError {
    /// The tree contains no nodes.
    Empty,
    /// Two nodes share the same id.
    DuplicateId(u64),
    /// A node has non-finite or negative-size bounds.
    InvalidBounds(u64),
    /// A node names itself as its parent.
    SelfParent(u64),
    /// A node references a parent that is not in the tree.
    MissingParent {
        /// Node holding the dangling reference.
        node: u64,
        /// Referenced parent id that does not exist.
        parent: u64,
    },
    /// The tree must contain exactly one node without a parent, but contains this many.
    RootCount(usize),
    /// A node is not reachable from the root (it belongs to a parent cycle or a detached loop).
    Unreachable(u64),
    /// [`UiaTree::focused`] names a node that is not in the tree.
    MissingFocused(u64),
    /// The `focused` flag of this node disagrees with [`UiaTree::focused`].
    FocusMismatch(u64),
}

impl fmt::Display for UiaTreeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("UI Automation tree contains no nodes"),
            Self::DuplicateId(id) => write!(formatter, "duplicate UI Automation node id {id}"),
            Self::InvalidBounds(id) => {
                write!(formatter, "node {id} has non-finite or negative bounds")
            }
            Self::SelfParent(id) => write!(formatter, "node {id} is its own parent"),
            Self::MissingParent { node, parent } => {
                write!(formatter, "node {node} references missing parent {parent}")
            }
            Self::RootCount(count) => write!(
                formatter,
                "UI Automation tree must have exactly one root, found {count}"
            ),
            Self::Unreachable(id) => {
                write!(formatter, "node {id} is not reachable from the root")
            }
            Self::MissingFocused(id) => {
                write!(formatter, "focused node {id} is not in the tree")
            }
            Self::FocusMismatch(id) => {
                write!(
                    formatter,
                    "node {id} focused flag disagrees with the tree focus"
                )
            }
        }
    }
}

impl std::error::Error for UiaTreeError {}

/// Flat, validated accessibility tree: one root, parent links by id, children in the order the
/// nodes appear in [`UiaTree::nodes`] (document order).
#[derive(Clone, Debug, PartialEq)]
pub struct UiaTree {
    /// Nodes in document order. The children of a node appear in the order they occur here.
    pub nodes: Vec<UiaNode>,
    /// Node that currently has keyboard focus; must match the single node whose `focused` flag
    /// is set.
    pub focused: Option<u64>,
}

impl UiaTree {
    /// Validates `nodes` and derives [`UiaTree::focused`] from the nodes' `focused` flags.
    ///
    /// # Errors
    ///
    /// Returns a [`UiaTreeError`] when the structure is not a single rooted tree, ids collide,
    /// bounds are invalid or more than one node is flagged focused.
    pub fn new(nodes: Vec<UiaNode>) -> Result<Self, UiaTreeError> {
        let mut focused = None;
        for node in &nodes {
            if node.focused {
                if focused.is_some() {
                    return Err(UiaTreeError::FocusMismatch(node.id));
                }
                focused = Some(node.id);
            }
        }
        let tree = Self { nodes, focused };
        tree.validate()?;
        Ok(tree)
    }

    /// Validates `nodes` with an explicit focused node, setting every node's `focused` flag to
    /// match `focused` (only that node ends up flagged).
    ///
    /// # Errors
    ///
    /// Returns a [`UiaTreeError`] when the structure is invalid or `focused` names a node that
    /// is not in `nodes`.
    pub fn with_focused(nodes: Vec<UiaNode>, focused: Option<u64>) -> Result<Self, UiaTreeError> {
        if let Some(id) = focused
            && !nodes.iter().any(|node| node.id == id)
        {
            return Err(UiaTreeError::MissingFocused(id));
        }
        let mut tree = Self { nodes, focused };
        for node in &mut tree.nodes {
            node.focused = Some(node.id) == focused;
        }
        tree.validate()?;
        Ok(tree)
    }

    /// Re-validates the tree (useful after mutating public fields).
    ///
    /// # Errors
    ///
    /// Returns the first [`UiaTreeError`] found.
    pub fn validate(&self) -> Result<(), UiaTreeError> {
        if self.nodes.is_empty() {
            return Err(UiaTreeError::Empty);
        }
        let mut ids = HashSet::with_capacity(self.nodes.len());
        for node in &self.nodes {
            if !node.bounds.is_valid() {
                return Err(UiaTreeError::InvalidBounds(node.id));
            }
            if !ids.insert(node.id) {
                return Err(UiaTreeError::DuplicateId(node.id));
            }
        }
        let mut roots = 0usize;
        for node in &self.nodes {
            match node.parent {
                None => roots += 1,
                Some(parent) => {
                    if parent == node.id {
                        return Err(UiaTreeError::SelfParent(node.id));
                    }
                    if !ids.contains(&parent) {
                        return Err(UiaTreeError::MissingParent {
                            node: node.id,
                            parent,
                        });
                    }
                }
            }
        }
        if roots != 1 {
            return Err(UiaTreeError::RootCount(roots));
        }
        // With exactly one root and every parent present, any node not reachable from the root
        // sits in a parent cycle.
        let root_id = self
            .nodes
            .iter()
            .find(|node| node.parent.is_none())
            .map(|node| node.id);
        let mut visited = HashSet::with_capacity(self.nodes.len());
        let mut stack: Vec<u64> = root_id.into_iter().collect();
        while let Some(id) = stack.pop() {
            if !visited.insert(id) {
                continue;
            }
            for child in self.nodes.iter().filter(|node| node.parent == Some(id)) {
                stack.push(child.id);
            }
        }
        if let Some(unreachable) = self.nodes.iter().find(|node| !visited.contains(&node.id)) {
            return Err(UiaTreeError::Unreachable(unreachable.id));
        }
        if let Some(focused) = self.focused {
            let Some(node) = self.node(focused) else {
                return Err(UiaTreeError::MissingFocused(focused));
            };
            if !node.focused {
                return Err(UiaTreeError::FocusMismatch(focused));
            }
        }
        if let Some(mismatch) = self
            .nodes
            .iter()
            .find(|node| node.focused && self.focused != Some(node.id))
        {
            return Err(UiaTreeError::FocusMismatch(mismatch.id));
        }
        Ok(())
    }

    /// The single root node (no parent), if present.
    pub fn root(&self) -> Option<&UiaNode> {
        self.nodes.iter().find(|node| node.parent.is_none())
    }

    /// Finds a node by id.
    pub fn node(&self, id: u64) -> Option<&UiaNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// Parent of a node, if any.
    pub fn parent(&self, id: u64) -> Option<&UiaNode> {
        let parent = self.node(id)?.parent?;
        self.node(parent)
    }

    /// Children of `id` in document order.
    pub fn children(&self, id: u64) -> impl Iterator<Item = &UiaNode> {
        self.nodes
            .iter()
            .filter(move |node| node.parent == Some(id))
    }

    /// First child of `id` in document order.
    pub fn first_child(&self, id: u64) -> Option<&UiaNode> {
        self.children(id).next()
    }

    /// Last child of `id` in document order.
    pub fn last_child(&self, id: u64) -> Option<&UiaNode> {
        self.children(id).last()
    }

    /// Next sibling of `id` among its parent's children.
    pub fn next_sibling(&self, id: u64) -> Option<&UiaNode> {
        let parent = self.node(id)?.parent?;
        self.children(parent)
            .skip_while(|node| node.id != id)
            .nth(1)
    }

    /// Previous sibling of `id` among its parent's children.
    pub fn previous_sibling(&self, id: u64) -> Option<&UiaNode> {
        let parent = self.node(id)?.parent?;
        let mut previous = None;
        for child in self.children(parent) {
            if child.id == id {
                return previous;
            }
            previous = Some(child);
        }
        None
    }

    /// Node that currently has keyboard focus, if any.
    pub fn focused_node(&self) -> Option<&UiaNode> {
        self.focused.and_then(|id| self.node(id))
    }

    /// Deepest node whose bounds contain the client-space point `(x, y)`; ties between nodes at
    /// the same depth are broken by later document order. Nodes with empty bounds never match.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<u64> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let mut best: Option<(usize, u64)> = None;
        for node in &self.nodes {
            if !node.bounds.contains(x, y) {
                continue;
            }
            let depth = self.depth(node.id);
            if best.is_none_or(|(best_depth, _)| depth >= best_depth) {
                best = Some((depth, node.id));
            }
        }
        best.map(|(_, id)| id)
    }

    fn depth(&self, id: u64) -> usize {
        let mut depth = 0usize;
        let mut current = self.node(id).and_then(|node| node.parent);
        while let Some(parent) = current {
            depth += 1;
            if depth > self.nodes.len() {
                break;
            }
            current = self.node(parent).and_then(|node| node.parent);
        }
        depth
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> UiaRect {
        UiaRect::new(x, y, width, height)
    }

    fn sample_tree() -> UiaTree {
        let nodes = vec![
            UiaNode::new(
                1,
                None,
                UiaRole::Window,
                "OChart",
                rect(0.0, 0.0, 800.0, 600.0),
            ),
            UiaNode::new(
                2,
                Some(1),
                UiaRole::Button,
                "Save",
                rect(10.0, 10.0, 80.0, 28.0),
            )
            .with_action(UiaAction::Invoke)
            .with_description("Ctrl+S")
            .with_focusable(true)
            .with_focused(true),
            UiaNode::new(
                3,
                Some(1),
                UiaRole::TextInput,
                "Symbol",
                rect(100.0, 10.0, 160.0, 28.0),
            )
            .with_value("BTCUSD")
            .with_action(UiaAction::SetValue)
            .with_focusable(true),
            UiaNode::new(
                4,
                Some(1),
                UiaRole::Group,
                "Tabs",
                rect(10.0, 60.0, 200.0, 40.0),
            ),
            UiaNode::new(
                5,
                Some(4),
                UiaRole::Tab,
                "General",
                rect(10.0, 60.0, 80.0, 32.0),
            )
            .with_action(UiaAction::Select)
            .with_selected(true),
            UiaNode::new(
                6,
                Some(4),
                UiaRole::Tab,
                "Appearance",
                rect(90.0, 60.0, 100.0, 32.0),
            )
            .with_action(UiaAction::Select)
            .with_selected(false),
            UiaNode::new(
                7,
                Some(1),
                UiaRole::List,
                "Watchlist",
                rect(10.0, 120.0, 300.0, 160.0),
            ),
            UiaNode::new(
                8,
                Some(7),
                UiaRole::ListItem,
                "BTCUSDT",
                rect(10.0, 120.0, 300.0, 24.0),
            )
            .with_value("64118.0")
            .with_action(UiaAction::Select)
            .with_selected(true),
            UiaNode::new(
                9,
                Some(7),
                UiaRole::ListItem,
                "ETHUSDT",
                rect(10.0, 144.0, 300.0, 24.0),
            )
            .with_value("3120.5")
            .with_action(UiaAction::Select)
            .with_selected(false),
            UiaNode::new(
                10,
                Some(1),
                UiaRole::CheckBox,
                "Show grid",
                rect(10.0, 300.0, 140.0, 24.0),
            )
            .with_action(UiaAction::Toggle)
            .with_checked(true)
            .with_focusable(true),
        ];
        UiaTree::new(nodes).expect("sample tree is valid")
    }

    #[test]
    fn rect_validation_and_containment() {
        assert!(rect(0.0, 0.0, 10.0, 10.0).is_valid());
        assert!(rect(-5.0, -5.0, 10.0, 10.0).is_valid());
        assert!(!rect(0.0, 0.0, f32::NAN, 10.0).is_valid());
        assert!(!rect(0.0, 0.0, 10.0, f32::INFINITY).is_valid());
        assert!(!rect(f32::NEG_INFINITY, 0.0, 10.0, 10.0).is_valid());
        assert!(!rect(0.0, 0.0, -1.0, 10.0).is_valid());
        let empty = rect(0.0, 0.0, 0.0, 10.0);
        assert!(empty.is_valid());
        assert!(empty.is_empty());
        assert!(!empty.contains(0.0, 5.0));

        let bounds = rect(10.0, 20.0, 100.0, 50.0);
        assert!(!bounds.is_empty());
        assert!(bounds.contains(10.0, 20.0));
        assert!(bounds.contains(109.9, 69.9));
        assert!(!bounds.contains(110.0, 69.0));
        assert!(!bounds.contains(50.0, 70.0));
        assert!(!bounds.contains(9.99, 30.0));
        assert!(!UiaRect::default().contains(f32::NAN, 0.0));
    }

    #[test]
    fn role_and_action_names_are_stable() {
        assert_eq!(UiaRole::TextInput.as_str(), "TextInput");
        assert_eq!(UiaRole::TabList.as_str(), "TabList");
        assert_eq!(UiaRole::Dialog.as_str(), "Dialog");
        assert_eq!(UiaAction::SetValue.as_str(), "SetValue");
        assert_eq!(UiaAction::Focus.as_str(), "Focus");
    }

    #[test]
    fn node_builders_set_fields_and_defaults() {
        let node = UiaNode::new(
            42,
            Some(1),
            UiaRole::Button,
            "Save",
            rect(1.0, 2.0, 3.0, 4.0),
        );
        assert_eq!(node.id, 42);
        assert_eq!(node.parent, Some(1));
        assert_eq!(node.name, "Save");
        assert!(node.enabled);
        assert!(!node.focusable);
        assert!(!node.focused);
        assert!(node.value.is_none());
        assert!(node.description.is_none());
        assert!(node.checked.is_none());
        assert!(node.selected.is_none());
        assert!(node.actions.is_empty());
        assert_eq!(node.value_text(), "");

        let node = node
            .with_value("v")
            .with_description("d")
            .with_bounds(rect(5.0, 6.0, 7.0, 8.0))
            .with_enabled(false)
            .with_focusable(true)
            .with_focused(true)
            .with_checked(true)
            .with_selected(false)
            .with_action(UiaAction::Invoke)
            .with_actions(&[UiaAction::Toggle, UiaAction::Invoke]);
        assert_eq!(node.value.as_deref(), Some("v"));
        assert_eq!(node.value_text(), "v");
        assert_eq!(node.description.as_deref(), Some("d"));
        assert_eq!(node.bounds, rect(5.0, 6.0, 7.0, 8.0));
        assert!(!node.enabled);
        assert!(node.focusable && node.focused);
        assert_eq!(node.checked, Some(true));
        assert_eq!(node.selected, Some(false));
        assert_eq!(
            node.actions,
            vec![UiaAction::Invoke, UiaAction::Toggle, UiaAction::Invoke]
        );
    }

    #[test]
    fn pattern_support_follows_role_and_actions() {
        let button = UiaNode::new(1, None, UiaRole::Button, "Save", rect(0.0, 0.0, 10.0, 10.0));
        assert!(!button.supports_invoke());
        assert!(!button.supports_value());
        assert!(!button.supports_toggle());
        assert!(!button.supports_selection_item());
        let button = button.with_action(UiaAction::Invoke);
        assert!(button.supports_invoke());
        assert!(button.supports(UiaAction::Invoke));

        // Text inputs always expose the Value pattern; only SetValue makes it writable.
        let read_only = UiaNode::new(
            2,
            None,
            UiaRole::TextInput,
            "Symbol",
            rect(0.0, 0.0, 1.0, 1.0),
        )
        .with_value("BTCUSD");
        assert!(read_only.supports_value());
        assert!(read_only.value_is_read_only());
        assert_eq!(read_only.value_text(), "BTCUSD");
        let editable = read_only.clone().with_action(UiaAction::SetValue);
        assert!(!editable.value_is_read_only());
        let disabled = editable.clone().with_enabled(false);
        assert!(disabled.value_is_read_only());

        // Combo boxes expose Value; other roles opt in with SetValue.
        let combo = UiaNode::new(
            3,
            None,
            UiaRole::ComboBox,
            "Timeframe",
            rect(0.0, 0.0, 1.0, 1.0),
        );
        assert!(combo.supports_value());
        let pane = UiaNode::new(4, None, UiaRole::Pane, "Chart", rect(0.0, 0.0, 1.0, 1.0))
            .with_value("O 1 H 2 L 0 C 1")
            .with_action(UiaAction::SetValue);
        assert!(pane.supports_value());
        assert!(!pane.value_is_read_only());

        let check = UiaNode::new(5, None, UiaRole::CheckBox, "Grid", rect(0.0, 0.0, 1.0, 1.0))
            .with_checked(false)
            .with_action(UiaAction::Toggle);
        assert!(check.supports_toggle());
        assert!(!check.supports_selection_item());

        // SelectionItem comes from the Select action; a selected flag alone does not advertise it.
        let flagged = UiaNode::new(6, None, UiaRole::ListItem, "A", rect(0.0, 0.0, 1.0, 1.0))
            .with_selected(true);
        assert!(!flagged.supports_selection_item());
        let selectable = flagged.clone().with_action(UiaAction::Select);
        assert!(selectable.supports_selection_item());
        // Focus is not a UIA pattern.
        let focus_only = flagged.with_action(UiaAction::Focus);
        assert!(!focus_only.supports_invoke());
        assert!(!focus_only.supports_selection_item());
    }

    #[test]
    fn tree_new_derives_focus_and_navigation_helpers_work() {
        let tree = sample_tree();
        assert_eq!(tree.focused, Some(2));
        assert_eq!(tree.root().map(|node| node.id), Some(1));
        assert_eq!(tree.focused_node().map(|node| node.id), Some(2));
        assert_eq!(tree.node(3).map(|node| node.name.as_str()), Some("Symbol"));
        assert!(tree.node(99).is_none());
        assert!(tree.root().is_some_and(|root| root.parent.is_none()));

        let children: Vec<u64> = tree.children(1).map(|node| node.id).collect();
        assert_eq!(children, vec![2, 3, 4, 7, 10]);
        assert_eq!(tree.first_child(1).map(|node| node.id), Some(2));
        assert_eq!(tree.last_child(1).map(|node| node.id), Some(10));
        assert_eq!(tree.first_child(4).map(|node| node.id), Some(5));
        assert_eq!(tree.last_child(4).map(|node| node.id), Some(6));
        assert!(tree.first_child(2).is_none());

        assert_eq!(tree.parent(5).map(|node| node.id), Some(4));
        assert!(tree.parent(1).is_none());
        assert!(tree.parent(99).is_none());

        assert_eq!(tree.next_sibling(2).map(|node| node.id), Some(3));
        assert_eq!(tree.next_sibling(3).map(|node| node.id), Some(4));
        assert_eq!(tree.next_sibling(5).map(|node| node.id), Some(6));
        assert!(tree.next_sibling(6).is_none());
        assert!(tree.next_sibling(1).is_none());
        assert!(tree.next_sibling(99).is_none());

        assert_eq!(tree.previous_sibling(3).map(|node| node.id), Some(2));
        assert_eq!(tree.previous_sibling(6).map(|node| node.id), Some(5));
        assert!(tree.previous_sibling(2).is_none());
        assert!(tree.previous_sibling(1).is_none());
        assert!(tree.previous_sibling(99).is_none());
    }

    #[test]
    fn tree_with_focused_normalises_flags() {
        let mut nodes = sample_tree().nodes;
        // Node 2 was focused; explicitly focus node 3 instead.
        let tree = UiaTree::with_focused(nodes.clone(), Some(3)).expect("valid tree");
        assert_eq!(tree.focused, Some(3));
        assert!(tree.node(3).is_some_and(|node| node.focused));
        assert!(tree.node(2).is_some_and(|node| !node.focused));

        // No focus at all clears every flag.
        let tree = UiaTree::with_focused(nodes.clone(), None).expect("valid tree");
        assert_eq!(tree.focused, None);
        assert!(tree.focused_node().is_none());
        assert!(tree.nodes.iter().all(|node| !node.focused));

        // Focus flag on the node itself is optional when passing the id explicitly.
        nodes[1].focused = false;
        nodes[2].focused = false;
        let tree = UiaTree::with_focused(nodes.clone(), Some(2)).expect("valid tree");
        assert_eq!(tree.focused, Some(2));
        assert!(tree.node(2).is_some_and(|node| node.focused));

        assert_eq!(
            UiaTree::with_focused(nodes, Some(1234)),
            Err(UiaTreeError::MissingFocused(1234))
        );
    }

    #[test]
    fn tree_validation_rejects_malformed_trees() {
        assert_eq!(UiaTree::new(Vec::new()), Err(UiaTreeError::Empty));

        let node =
            |id, parent| UiaNode::new(id, parent, UiaRole::Group, "n", rect(0.0, 0.0, 1.0, 1.0));

        // Duplicate ids.
        assert_eq!(
            UiaTree::new(vec![node(1, None), node(1, Some(1))]),
            Err(UiaTreeError::DuplicateId(1))
        );

        // Invalid bounds.
        let bad = UiaNode::new(2, Some(1), UiaRole::Button, "b", rect(0.0, 0.0, -1.0, 1.0));
        assert_eq!(
            UiaTree::new(vec![node(1, None), bad]),
            Err(UiaTreeError::InvalidBounds(2))
        );

        // Dangling parent.
        assert_eq!(
            UiaTree::new(vec![node(1, None), node(2, Some(9))]),
            Err(UiaTreeError::MissingParent { node: 2, parent: 9 })
        );

        // Self parent counts as a second root-less node and a self reference.
        assert_eq!(
            UiaTree::new(vec![node(1, None), node(2, Some(2))]),
            Err(UiaTreeError::SelfParent(2))
        );

        // Zero or several roots.
        assert_eq!(
            UiaTree::new(vec![node(1, Some(2)), node(2, Some(1))]),
            Err(UiaTreeError::RootCount(0))
        );
        assert_eq!(
            UiaTree::new(vec![node(1, None), node(2, None)]),
            Err(UiaTreeError::RootCount(2))
        );

        // Parent cycle detached from the root is unreachable.
        assert_eq!(
            UiaTree::new(vec![node(1, None), node(2, Some(3)), node(3, Some(2))]),
            Err(UiaTreeError::Unreachable(2))
        );

        // Two focused nodes.
        let a = node(1, None).with_focused(true);
        let b = node(2, Some(1)).with_focused(true);
        assert_eq!(
            UiaTree::new(vec![a, b]),
            Err(UiaTreeError::FocusMismatch(2))
        );

        // Focus flag without a matching tree focus and vice versa.
        let flagged = UiaTree {
            nodes: vec![node(1, None).with_focused(true)],
            focused: None,
        };
        assert_eq!(flagged.validate(), Err(UiaTreeError::FocusMismatch(1)));
        let missing_flag = UiaTree {
            nodes: vec![node(1, None)],
            focused: Some(1),
        };
        assert_eq!(missing_flag.validate(), Err(UiaTreeError::FocusMismatch(1)));
        let ghost = UiaTree {
            nodes: vec![node(1, None)],
            focused: Some(7),
        };
        assert_eq!(ghost.validate(), Err(UiaTreeError::MissingFocused(7)));
    }

    #[test]
    fn tree_error_display_is_descriptive() {
        let messages = [
            UiaTreeError::Empty.to_string(),
            UiaTreeError::DuplicateId(4).to_string(),
            UiaTreeError::InvalidBounds(5).to_string(),
            UiaTreeError::SelfParent(6).to_string(),
            UiaTreeError::MissingParent { node: 2, parent: 9 }.to_string(),
            UiaTreeError::RootCount(2).to_string(),
            UiaTreeError::Unreachable(8).to_string(),
            UiaTreeError::MissingFocused(7).to_string(),
            UiaTreeError::FocusMismatch(3).to_string(),
        ];
        for message in messages {
            assert!(!message.is_empty());
        }
        assert!(
            UiaTreeError::MissingParent { node: 2, parent: 9 }
                .to_string()
                .contains("missing parent 9")
        );
    }

    #[test]
    fn hit_test_prefers_deepest_node_and_skips_empty_bounds() {
        let tree = sample_tree();
        // Tab 5 lies inside the Tabs group inside the window.
        assert_eq!(tree.hit_test(20.0, 70.0), Some(5));
        // Right half of the group hits the second tab.
        assert_eq!(tree.hit_test(150.0, 70.0), Some(6));
        // Group padding outside any tab hits the group container.
        assert_eq!(tree.hit_test(200.0, 95.0), Some(4));
        // Empty area of the window hits the root.
        assert_eq!(tree.hit_test(790.0, 590.0), Some(1));
        // List row overlap resolves to the row (deeper than the list).
        assert_eq!(tree.hit_test(250.0, 130.0), Some(8));
        // Outside the window bounds.
        assert_eq!(tree.hit_test(-1.0, 70.0), None);
        assert_eq!(tree.hit_test(f32::NAN, 70.0), None);

        // A node with empty (clipped) bounds never matches; ties go to the later node.
        let nodes = vec![
            UiaNode::new(1, None, UiaRole::Window, "W", rect(0.0, 0.0, 100.0, 100.0)),
            UiaNode::new(
                2,
                Some(1),
                UiaRole::Button,
                "Clipped",
                rect(10.0, 10.0, 0.0, 20.0),
            ),
            UiaNode::new(
                3,
                Some(1),
                UiaRole::Button,
                "First",
                rect(10.0, 10.0, 20.0, 20.0),
            ),
            UiaNode::new(
                4,
                Some(1),
                UiaRole::Button,
                "Second",
                rect(10.0, 10.0, 20.0, 20.0),
            ),
        ];
        let tree = UiaTree::new(nodes).expect("valid tree");
        assert_eq!(tree.hit_test(15.0, 15.0), Some(4));
    }

    #[test]
    fn action_requests_carry_node_action_and_optional_value() {
        let invoke = UiaActionRequest::new(7, UiaAction::Invoke);
        assert_eq!(invoke.node_id, 7);
        assert_eq!(invoke.action, UiaAction::Invoke);
        assert_eq!(invoke.value, None);

        let set = UiaActionRequest::set_value(8, "ETHUSD");
        assert_eq!(set.action, UiaAction::SetValue);
        assert_eq!(set.value.as_deref(), Some("ETHUSD"));

        let focus = UiaActionRequest::focus(9);
        assert_eq!(focus.action, UiaAction::Focus);
        assert_eq!(focus.value, None);
    }
}
