//! Accessibility semantics tree built alongside the visual widget tree.
//!
//! Every frame returns a tree of [`SemanticsNode`]s in [`UiOutput::semantics`](crate::UiOutput::semantics).
//! Bounds are physical pixels in client coordinates. A Windows UI Automation provider can
//! consume this tree directly; headless tests assert roles, names, states and bounds.

use ochart_render::Rect;

use crate::id::Id;

/// UI Automation-like control role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// Generic grouping container.
    Group,
    /// Top-level window or modal overlay (for example the command palette surface).
    Window,
    /// Modal dialog.
    Dialog,
    /// Push button (including icon buttons).
    Button,
    /// Checkbox or on/off switch.
    CheckBox,
    /// One option inside a radio group.
    RadioButton,
    /// Tab strip container.
    TabList,
    /// One tab inside a tab strip.
    Tab,
    /// Editable single-line text field (also numeric inputs).
    TextInput,
    /// Dropdown / select control.
    ComboBox,
    /// Selectable list (virtualized watchlist).
    List,
    /// One list row.
    ListItem,
    /// Tooltip popup.
    ToolTip,
    /// Read-only text label.
    Text,
    /// Heading text.
    Heading,
    /// Slider / range control.
    Slider,
    /// Progress indicator or spinner.
    ProgressBar,
    /// Toolbar container.
    ToolBar,
    /// Status strip container.
    StatusBar,
    /// Splitter handle (`Thumb` / `RangeValue` in UI Automation).
    Splitter,
    /// Popup menu container.
    Menu,
    /// One menu item.
    MenuItem,
    /// Chart pane placeholder.
    Pane,
}

/// Bit flags describing the state of a semantics node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct StateFlags(u32);

impl StateFlags {
    /// The control is disabled and not focusable.
    pub const DISABLED: Self = Self(1 << 0);
    /// The control can receive keyboard focus.
    pub const FOCUSABLE: Self = Self(1 << 1);
    /// The control currently has keyboard focus.
    pub const FOCUSED: Self = Self(1 << 2);
    /// The item is selected.
    pub const SELECTED: Self = Self(1 << 3);
    /// The item is checked.
    pub const CHECKED: Self = Self(1 << 4);
    /// The item is partially checked.
    pub const MIXED: Self = Self(1 << 5);
    /// The control or item is expanded (open popup / menu).
    pub const EXPANDED: Self = Self(1 << 6);
    /// The control is pressed / toggled on.
    pub const PRESSED: Self = Self(1 << 7);
    /// The text field is read-only.
    pub const READONLY: Self = Self(1 << 8);
    /// The field is required.
    pub const REQUIRED: Self = Self(1 << 9);
    /// The field value is invalid.
    pub const INVALID: Self = Self(1 << 10);
    /// The control is busy.
    pub const BUSY: Self = Self(1 << 11);
    /// The dialog is modal.
    pub const MODAL: Self = Self(1 << 12);
    /// Live region announcing politely.
    pub const LIVE_POLITE: Self = Self(1 << 13);
    /// Live region announcing assertively.
    pub const LIVE_ASSERTIVE: Self = Self(1 << 14);

    /// Raw bits.
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// True when no flag is set.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// True when every flag in `other` is set.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Sets every flag in `other`.
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// Clears every flag in `other`.
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    /// Returns a copy with every flag in `other` set.
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOr for StateFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for StateFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// Actions a semantics node supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SemanticsAction {
    /// Invoke the default action (click / Enter).
    Invoke,
    /// Toggle a checkbox or switch.
    Toggle,
    /// Select the item or option.
    Select,
    /// Expand the control (open dropdown or menu).
    Expand,
    /// Collapse the control.
    Collapse,
    /// Set the value of an editable field or range control.
    SetValue,
    /// Increment a numeric or range control.
    Increment,
    /// Decrement a numeric or range control.
    Decrement,
    /// Scroll the container.
    Scroll,
    /// Move keyboard focus to the control.
    Focus,
    /// Open a context menu.
    ShowContextMenu,
    /// Realize a virtualized item.
    Realize,
}

/// One node of the accessibility tree.
#[derive(Clone, Debug, PartialEq)]
pub struct SemanticsNode {
    /// Stable widget id.
    pub id: Id,
    /// Control role.
    pub role: Role,
    /// Accessible name (label, text content or icon name).
    pub name: String,
    /// Accessible value (text field contents, slider value, selected option).
    pub value: Option<String>,
    /// Help text / description (validation message, shortcut, tooltip detail).
    pub description: Option<String>,
    /// State flags.
    pub state: StateFlags,
    /// Supported actions.
    pub actions: Vec<SemanticsAction>,
    /// Bounds in physical client pixels; empty when fully clipped.
    pub bounds: Rect,
    /// Child nodes.
    pub children: Vec<SemanticsNode>,
}

impl SemanticsNode {
    /// Creates a node with the given id, role, name and bounds.
    pub fn new(id: Id, role: Role, name: impl Into<String>, bounds: Rect) -> Self {
        Self {
            id,
            role,
            name: name.into(),
            value: None,
            description: None,
            state: StateFlags::default(),
            actions: Vec::new(),
            bounds,
            children: Vec::new(),
        }
    }

    /// Sets the value string.
    pub fn with_value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// Sets the description / help text.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Adds state flags.
    pub fn with_state(mut self, state: StateFlags) -> Self {
        self.state.insert(state);
        self
    }

    /// Sets the supported actions.
    pub fn with_actions(mut self, actions: &[SemanticsAction]) -> Self {
        self.actions = actions.to_vec();
        self
    }

    /// Appends a child node.
    pub fn with_child(mut self, child: SemanticsNode) -> Self {
        self.children.push(child);
        self
    }

    /// Depth-first search for the node with the given id.
    pub fn find(&self, id: Id) -> Option<&SemanticsNode> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }

    /// Collects every node with the given role in depth-first order.
    pub fn find_all(&self, role: Role, out: &mut Vec<SemanticsNode>) {
        if self.role == role {
            out.push(self.clone());
        }
        for child in &self.children {
            child.find_all(role, out);
        }
    }

    /// Visits this node and every descendant in depth-first pre-order.
    pub fn visit(&self, visitor: &mut dyn FnMut(&SemanticsNode)) {
        visitor(self);
        for child in &self.children {
            child.visit(visitor);
        }
    }

    /// Total number of nodes in this subtree.
    pub fn node_count(&self) -> usize {
        1 + self
            .children
            .iter()
            .map(SemanticsNode::node_count)
            .sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_and_tree_queries() {
        let mut flags = StateFlags::FOCUSABLE | StateFlags::FOCUSED;
        flags.insert(StateFlags::DISABLED);
        assert!(flags.contains(StateFlags::FOCUSED));
        assert!(!flags.contains(StateFlags::SELECTED));
        assert!(StateFlags::default().is_empty());
        flags.remove(StateFlags::DISABLED);
        assert!(!flags.contains(StateFlags::DISABLED));
        assert!(!flags.is_empty());
        assert_ne!(StateFlags::default().bits(), flags.bits());

        let root = SemanticsNode::new(
            Id::new("root"),
            Role::Window,
            "Root",
            Rect::new(0.0, 0.0, 100.0, 100.0),
        )
        .with_child(
            SemanticsNode::new(Id::new("a"), Role::Button, "A", Rect::default())
                .with_value("v")
                .with_description("d")
                .with_actions(&[SemanticsAction::Invoke])
                .with_state(StateFlags::FOCUSABLE),
        )
        .with_child(SemanticsNode::new(
            Id::new("b"),
            Role::Text,
            "B",
            Rect::default(),
        ));
        assert_eq!(root.node_count(), 3);
        assert_eq!(
            root.find(Id::new("a")).map(|node| node.name.as_str()),
            Some("A")
        );
        assert!(root.find(Id::new("missing")).is_none());
        let mut buttons = Vec::new();
        root.find_all(Role::Button, &mut buttons);
        assert_eq!(buttons.len(), 1);
        let mut names = Vec::new();
        root.visit(&mut |node| names.push(node.name.clone()));
        assert_eq!(names, vec!["Root", "A", "B"]);
    }
}
