//! Option structs for widgets that take more than a couple of parameters.

use crate::id::Id;
use crate::painter::BuiltinIcon;
use crate::theme::StatusKind;

/// Configuration for [`UiFrame::virtual_list`](crate::UiFrame::virtual_list).
#[derive(Clone, Debug, PartialEq)]
pub struct VirtualListConfig {
    /// Fixed row height in logical pixels.
    pub row_height: f32,
    /// Total number of items.
    pub item_count: usize,
    /// Extra rows realized above and below the visible window (default 4).
    pub overscan: usize,
    /// Application-selected item; the toolkit keeps its own effective selection and emits
    /// [`UiAction::ListSelected`](crate::UiAction::ListSelected) on change.
    pub selected: Option<usize>,
    /// Explicit viewport height; `None` fills the remaining height of the parent.
    pub height: Option<f32>,
}

impl VirtualListConfig {
    /// Creates a configuration with overscan 4 and fill height.
    pub fn new(row_height: f32, item_count: usize) -> Self {
        Self {
            row_height,
            item_count,
            overscan: 4,
            selected: None,
            height: None,
        }
    }

    /// Sets the overscan row count.
    pub fn overscan(mut self, overscan: usize) -> Self {
        self.overscan = overscan;
        self
    }

    /// Sets the application-selected row.
    pub fn selected(mut self, selected: Option<usize>) -> Self {
        self.selected = selected;
        self
    }

    /// Sets an explicit viewport height in logical pixels.
    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }
}

/// Options for [`UiFrame::text_input_with`](crate::UiFrame::text_input_with).
#[derive(Clone, Debug, PartialEq)]
pub struct TextInputOptions<'a> {
    /// Placeholder shown when the buffer is empty.
    pub placeholder: &'a str,
    /// Accessible name (field label); falls back to the placeholder.
    pub label: Option<&'a str>,
    /// Width in logical pixels when `fill` is false (default 200).
    pub width: f32,
    /// Stretch to the available width of the parent instead of using `width`.
    pub fill: bool,
}

impl<'a> TextInputOptions<'a> {
    /// Creates options with a placeholder and a 200 DIP width.
    pub fn new(placeholder: &'a str) -> Self {
        Self {
            placeholder,
            label: None,
            width: 200.0,
            fill: false,
        }
    }

    /// Sets the accessible label.
    pub fn label(mut self, label: &'a str) -> Self {
        self.label = Some(label);
        self
    }

    /// Sets the logical width.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self.fill = false;
        self
    }

    /// Stretches the input to the available width.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }
}

/// Options for [`UiFrame::numeric_input_with`](crate::UiFrame::numeric_input_with).
#[derive(Clone, Debug, PartialEq)]
pub struct NumericInputOptions<'a> {
    /// Minimum allowed value.
    pub min: f64,
    /// Maximum allowed value.
    pub max: f64,
    /// Step applied by Up/Down, Shift+Up/Down and the +/- buttons.
    pub step: f64,
    /// Number of decimals shown when formatted.
    pub decimals: usize,
    /// Accessible name (field label).
    pub label: Option<&'a str>,
    /// Width in logical pixels (default 132).
    pub width: f32,
}

impl<'a> NumericInputOptions<'a> {
    /// Creates options with range `-1e12..=1e12`, step 1 and two decimals.
    pub fn new() -> Self {
        Self {
            min: -1.0e12,
            max: 1.0e12,
            step: 1.0,
            decimals: 2,
            label: None,
            width: 132.0,
        }
    }

    /// Sets the allowed range.
    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.min = min;
        self.max = max;
        self
    }

    /// Sets the step.
    pub fn step(mut self, step: f64) -> Self {
        self.step = step;
        self
    }

    /// Sets the decimal places.
    pub fn decimals(mut self, decimals: usize) -> Self {
        self.decimals = decimals;
        self
    }

    /// Sets the accessible label.
    pub fn label(mut self, label: &'a str) -> Self {
        self.label = Some(label);
        self
    }

    /// Sets the logical width.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }
}

impl Default for NumericInputOptions<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// Options for [`UiFrame::dropdown_with`](crate::UiFrame::dropdown_with).
#[derive(Clone, Debug, PartialEq)]
pub struct DropdownOptions<'a> {
    /// Width of the closed dropdown button in logical pixels (default 120).
    pub width: f32,
    /// Accessible name.
    pub label: Option<&'a str>,
    /// Option indices rendered dimmed that cannot be highlighted, selected or activated.
    pub disabled: Vec<usize>,
}

impl<'a> DropdownOptions<'a> {
    /// Creates options with a 120 DIP width.
    pub fn new() -> Self {
        Self {
            width: 120.0,
            label: None,
            disabled: Vec::new(),
        }
    }

    /// Sets the closed-button width.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Sets the accessible label.
    pub fn label(mut self, label: &'a str) -> Self {
        self.label = Some(label);
        self
    }

    /// Marks option indices as disabled (dimmed, skipped by keyboard navigation, hover and
    /// click activation, and exposed with the disabled semantics state). Out-of-range indices
    /// are ignored.
    pub fn disabled(mut self, indices: impl IntoIterator<Item = usize>) -> Self {
        self.disabled = indices.into_iter().collect();
        self
    }
}

impl Default for DropdownOptions<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// Options for [`UiFrame::slider_with`](crate::UiFrame::slider_with).
#[derive(Clone, Debug, PartialEq)]
pub struct SliderOptions<'a> {
    /// Width of the slider control in logical pixels (default 200).
    pub width: f32,
    /// Show the formatted numeric value to the right of the track.
    pub show_value: bool,
    /// Optional label shown to the left of the track.
    pub label: Option<&'a str>,
}

impl<'a> SliderOptions<'a> {
    /// Creates options with a 200 DIP width and a visible value.
    pub fn new() -> Self {
        Self {
            width: 200.0,
            show_value: true,
            label: None,
        }
    }

    /// Sets the logical width.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Shows or hides the numeric value.
    pub fn show_value(mut self, show: bool) -> Self {
        self.show_value = show;
        self
    }

    /// Sets the accessible label and visual label.
    pub fn label(mut self, label: &'a str) -> Self {
        self.label = Some(label);
        self
    }
}

impl Default for SliderOptions<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// Options for [`UiFrame::modal_with`](crate::UiFrame::modal_with).
#[derive(Clone, Debug, PartialEq)]
pub struct ModalOptions<'a> {
    /// Dialog title shown in the header.
    pub title: &'a str,
    /// Preferred width in logical pixels (clamped to `window - 32`).
    pub width: f32,
    /// Whether Escape, the close button and scrim clicks close the dialog.
    pub dismissible: bool,
}

impl<'a> ModalOptions<'a> {
    /// Creates options for a 520 DIP wide dismissible dialog titled `title`.
    pub fn new(title: &'a str) -> Self {
        Self {
            title,
            width: 520.0,
            dismissible: true,
        }
    }

    /// Sets the preferred width.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Makes the dialog non-dismissible (no close button, Escape and scrim do nothing).
    pub fn dismissible(mut self, dismissible: bool) -> Self {
        self.dismissible = dismissible;
        self
    }
}

/// Options for [`UiFrame::toast`](crate::UiFrame::toast).
#[derive(Clone, Debug, PartialEq)]
pub struct ToastOptions<'a> {
    /// Status kind controlling colour, icon, dwell and UIA politeness.
    pub kind: StatusKind,
    /// Bold title line.
    pub title: &'a str,
    /// Secondary message line.
    pub message: &'a str,
    /// Optional action button `(id, label)` such as Undo.
    pub action: Option<(Id, &'a str)>,
}

impl<'a> ToastOptions<'a> {
    fn with(kind: StatusKind, title: &'a str, message: &'a str) -> Self {
        Self {
            kind,
            title,
            message,
            action: None,
        }
    }

    /// Informational toast.
    pub fn info(title: &'a str, message: &'a str) -> Self {
        Self::with(StatusKind::Info, title, message)
    }

    /// Success toast.
    pub fn success(title: &'a str, message: &'a str) -> Self {
        Self::with(StatusKind::Success, title, message)
    }

    /// Warning toast.
    pub fn warning(title: &'a str, message: &'a str) -> Self {
        Self::with(StatusKind::Warning, title, message)
    }

    /// Error toast (persists until dismissed by the application).
    pub fn error(title: &'a str, message: &'a str) -> Self {
        Self::with(StatusKind::Error, title, message)
    }

    /// Adds an action button.
    pub fn action(mut self, id: Id, label: &'a str) -> Self {
        self.action = Some((id, label));
        self
    }
}

/// Options for [`UiFrame::empty_state`](crate::UiFrame::empty_state).
#[derive(Clone, Debug, PartialEq)]
pub struct EmptyStateOptions<'a> {
    /// Icon shown above the title.
    pub icon: BuiltinIcon,
    /// Short title.
    pub title: &'a str,
    /// Hint text (wrapped, centered).
    pub hint: &'a str,
    /// Optional primary action `(id, label)`.
    pub action: Option<(Id, &'a str)>,
}

impl<'a> EmptyStateOptions<'a> {
    /// Creates an empty state without an action button.
    pub fn new(icon: BuiltinIcon, title: &'a str, hint: &'a str) -> Self {
        Self {
            icon,
            title,
            hint,
            action: None,
        }
    }

    /// Adds a primary action button.
    pub fn action(mut self, id: Id, label: &'a str) -> Self {
        self.action = Some((id, label));
        self
    }
}

/// Options for [`UiFrame::menu_item_with`](crate::UiFrame::menu_item_with).
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItemOptions<'a> {
    /// Item label.
    pub label: &'a str,
    /// Right-aligned shortcut hint (for example `"Ctrl+O"`).
    pub shortcut: Option<&'a str>,
    /// Disabled items are dimmed, skipped by keyboard navigation and not clickable.
    pub enabled: bool,
    /// Renders the item in the danger colour.
    pub danger: bool,
    /// Optional checkable state (shows a check glyph when `Some(true)`).
    pub checked: Option<bool>,
    /// When true, activating this menu item leaves the popup open (for in-place toggles).
    pub keep_open: bool,
}

impl<'a> MenuItemOptions<'a> {
    /// Creates an enabled item without shortcut or check mark.
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            shortcut: None,
            enabled: true,
            danger: false,
            checked: None,
            keep_open: false,
        }
    }

    /// Sets the shortcut hint.
    pub fn shortcut(mut self, shortcut: &'a str) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    /// Enables or disables the item.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Uses the danger colour.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Sets the checkable state.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    /// Keeps the menu open when this item is activated (in-place checkbox toggles).
    pub fn keep_open(mut self) -> Self {
        self.keep_open = true;
        self
    }
}
