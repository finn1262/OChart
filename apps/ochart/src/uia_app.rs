//! App-side UI Automation wiring: flattens the toolkit semantics tree into a validated
//! `ochart_platform::uia::UiaTree` following `docs/uia.md` section 5 and dispatches polled
//! `UiaActionRequest` values back into the same handlers the pointer/keyboard paths use.

use ochart_platform::{UiaAction, UiaNode, UiaRect, UiaRole, UiaTree, UiaTreeError};
use ochart_render::Rect;
use ochart_ui::{Id, Role, SemanticsAction, SemanticsNode, StateFlags, UiOutput};

/// Maps a toolkit semantics role to its UI Automation role.
pub const fn uia_role(role: Role) -> UiaRole {
    match role {
        Role::Group => UiaRole::Group,
        Role::Window => UiaRole::Window,
        Role::Dialog => UiaRole::Dialog,
        Role::Button => UiaRole::Button,
        Role::CheckBox => UiaRole::CheckBox,
        Role::RadioButton => UiaRole::RadioButton,
        Role::TabList => UiaRole::TabList,
        Role::Tab => UiaRole::Tab,
        Role::TextInput => UiaRole::TextInput,
        Role::ComboBox => UiaRole::ComboBox,
        Role::List => UiaRole::List,
        Role::ListItem => UiaRole::ListItem,
        Role::ToolTip => UiaRole::ToolTip,
        Role::Text => UiaRole::Text,
        Role::Heading => UiaRole::Heading,
        Role::Slider => UiaRole::Slider,
        Role::ProgressBar => UiaRole::ProgressBar,
        Role::ToolBar => UiaRole::ToolBar,
        Role::StatusBar => UiaRole::StatusBar,
        Role::Splitter => UiaRole::Splitter,
        Role::Menu => UiaRole::Menu,
        Role::MenuItem => UiaRole::MenuItem,
        Role::Pane => UiaRole::Pane,
    }
}

fn uia_rect(bounds: Rect) -> UiaRect {
    let clean = |value: f32, fallback: f32| if value.is_finite() { value } else { fallback };
    UiaRect {
        x: clean(bounds.x, 0.0),
        y: clean(bounds.y, 0.0),
        width: clean(bounds.w, 0.0).max(0.0),
        height: clean(bounds.h, 0.0).max(0.0),
    }
}

/// Projects one semantics node and its descendants in depth-first pre-order.
fn project_node(node: &SemanticsNode, parent: Option<u64>, out: &mut Vec<UiaNode>) {
    let id = node.id.raw();
    let state = node.state;
    let enabled = !state.contains(StateFlags::DISABLED);
    let toggle_role = matches!(node.role, Role::CheckBox | Role::RadioButton);
    let checked = if toggle_role {
        if state.contains(StateFlags::MIXED) {
            None
        } else {
            Some(state.contains(StateFlags::CHECKED))
        }
    } else {
        None
    };
    let mut projected = UiaNode::new(
        id,
        parent,
        uia_role(node.role),
        node.name.clone(),
        uia_rect(node.bounds),
    )
    .with_enabled(enabled)
    .with_focusable(state.contains(StateFlags::FOCUSABLE))
    .with_focused(state.contains(StateFlags::FOCUSED))
    .with_selected(state.contains(StateFlags::SELECTED))
    .with_bounds(uia_rect(node.bounds));
    if let Some(checked) = checked {
        projected = projected.with_checked(checked);
    }
    if let Some(value) = &node.value {
        projected = projected.with_value(value.clone());
    }
    if let Some(description) = &node.description {
        projected = projected.with_description(description.clone());
    }
    // Checked is tri-state: MIXED clears the checked flag (indeterminate). The builder cannot
    // express "indeterminate" directly, so explicitly clear it for MIXED toggle roles.
    if toggle_role && state.contains(StateFlags::MIXED) {
        projected.checked = None;
    }
    let mut actions = Vec::new();
    for action in &node.actions {
        match action {
            SemanticsAction::Invoke => actions.push(UiaAction::Invoke),
            SemanticsAction::Toggle => actions.push(UiaAction::Toggle),
            SemanticsAction::Select => actions.push(UiaAction::Select),
            SemanticsAction::SetValue => actions.push(UiaAction::SetValue),
            _ => {}
        }
    }
    projected.actions = actions;
    out.push(projected);
    for child in &node.children {
        project_node(child, Some(id), out);
    }
}

/// Flattens semantics roots into a validated `UiaTree`.
///
/// Returns `Ok(None)` when there are no semantics nodes. Multiple roots are wrapped in a
/// synthetic `Window` root so the tree stays valid.
pub fn project_semantics(
    roots: &[SemanticsNode],
    focused: Option<Id>,
    size: (u32, u32),
) -> Result<Option<UiaTree>, UiaTreeError> {
    if roots.is_empty() {
        return Ok(None);
    }
    let mut nodes = Vec::new();
    if roots.len() == 1 {
        project_node(&roots[0], None, &mut nodes);
    } else {
        let root_id = ochart_ui::id("uia.virtual_root").raw();
        nodes.push(UiaNode::new(
            root_id,
            None,
            UiaRole::Window,
            "OChart",
            UiaRect {
                x: 0.0,
                y: 0.0,
                width: size.0 as f32,
                height: size.1 as f32,
            },
        ));
        for root in roots {
            project_node(root, Some(root_id), &mut nodes);
        }
    }
    let focused_raw = focused.and_then(|id| {
        let raw = id.raw();
        nodes.iter().any(|node| node.id == raw).then_some(raw)
    });
    let tree = UiaTree::with_focused(nodes, focused_raw)?;
    tree.validate()?;
    Ok(Some(tree))
}

/// Projects a rendered frame's semantics tree into a `UiaTree`.
pub fn project_output(output: &UiOutput) -> Result<Option<UiaTree>, UiaTreeError> {
    project_semantics(&output.semantics, output.focused, output.size)
}

/// Derives the zero-based item index of a virtual-list row from its derived child id
/// (`parent.child("item#N")`), so UIA selection works even when earlier rows are virtualized
/// out.
///
/// The lookup mirrors the toolkit's FNV-1a child-id hashing without allocating, scans at most
/// `max_items` entries (the real list length, so rows beyond 5000 still resolve) and returns at
/// the first match.
pub fn realized_item_index(parent: Id, child_raw: u64, max_items: usize) -> Option<usize> {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    const PREFIX: &[u8] = b"item#";
    let parent_bytes = parent.raw().to_le_bytes();
    let mut name = [0u8; PREFIX.len() + 20];
    name[..PREFIX.len()].copy_from_slice(PREFIX);
    let mut digits = [0u8; 20];
    for index in 0..max_items {
        let mut value = index;
        let mut digit_count = 0usize;
        loop {
            digits[digit_count] = b'0' + (value % 10) as u8;
            digit_count += 1;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        for position in 0..digit_count {
            name[PREFIX.len() + position] = digits[digit_count - 1 - position];
        }
        let mut hash = OFFSET;
        for &byte in &name[..PREFIX.len() + digit_count] {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(PRIME);
        }
        for &byte in &parent_bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(PRIME);
        }
        if hash == child_raw {
            return Some(index);
        }
    }
    None
}

/// Finds the index of `child_id` among its parent's children (document order), used to turn a
/// UIA `Select` on a tab or list item into the toolkit's index-based action.
pub fn child_index(tree: &UiaTree, child_id: u64) -> Option<(u64, u64, usize)> {
    let node = tree.node(child_id)?;
    let parent = node.parent?;
    let index = tree
        .children(parent)
        .position(|sibling| sibling.id == child_id)?;
    Some((parent, node.id, index))
}
