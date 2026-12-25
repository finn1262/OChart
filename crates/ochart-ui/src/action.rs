//! Actions emitted by the UI toolkit for the application to process after a frame.

use crate::id::Id;

/// A user-visible outcome produced while routing input through one frame.
///
/// Actions are delivered in [`UiOutput::actions`](crate::UiOutput::actions) in the order they
/// occurred. The application processes them after [`Ui::frame`](crate::Ui::frame) returns and
/// updates its own state; the toolkit never mutates application data directly.
#[derive(Clone, Debug, PartialEq)]
pub enum UiAction {
    /// A button, icon button, menu item, empty-state action or list row was activated.
    Clicked(Id),
    /// A checkbox or switch changed state; `value` is the requested new state.
    Toggled {
        /// Widget id.
        id: Id,
        /// Requested new state.
        value: bool,
    },
    /// A text input or numeric input buffer changed.
    TextChanged {
        /// Widget id.
        id: Id,
        /// Full text after the edit.
        text: String,
    },
    /// Enter was pressed in a single-line text or numeric input.
    TextSubmitted {
        /// Widget id.
        id: Id,
        /// Current text.
        text: String,
    },
    /// Escape reverted a text or numeric input to its value at focus time.
    TextCancelled {
        /// Widget id.
        id: Id,
        /// Restored text.
        text: String,
    },
    /// A tab strip selected a tab.
    TabSelected {
        /// Tab strip id.
        id: Id,
        /// Zero-based index of the selected tab.
        index: usize,
    },
    /// A radio group selected an option.
    RadioSelected {
        /// Radio group id.
        id: Id,
        /// Zero-based option index.
        index: usize,
    },
    /// A dropdown selected an option.
    DropdownSelected {
        /// Dropdown id.
        id: Id,
        /// Zero-based option index.
        index: usize,
    },
    /// A slider value changed by dragging or keyboard.
    SliderChanged {
        /// Slider id.
        id: Id,
        /// New value.
        value: f32,
    },
    /// A numeric input committed a new value.
    NumericChanged {
        /// Numeric input id.
        id: Id,
        /// New value.
        value: f64,
    },
    /// A virtual list selection changed.
    ListSelected {
        /// List id.
        id: Id,
        /// Zero-based item index.
        index: usize,
    },
    /// A virtual list item was activated (Enter or double click).
    ListItemActivated {
        /// List id.
        id: Id,
        /// Zero-based item index.
        index: usize,
    },
    /// A splitter was dragged or resized with the keyboard.
    SplitterChanged {
        /// Splitter id.
        id: Id,
        /// New logical size of the first pane.
        value: f32,
    },
    /// A scroll area or virtual list scrolled.
    Scroll {
        /// Scroll container id.
        id: Id,
        /// New vertical offset in logical pixels.
        offset: f32,
    },
    /// A registered command ran: from a shortcut, the command palette or the application.
    Command(String),
    /// A dropdown, menu or context menu popup closed without selecting an item.
    MenuClosed(Id),
    /// A modal dialog was closed by Escape, the close button or a scrim click.
    ModalClosed(Id),
    /// The action button of a toast was clicked.
    ToastAction {
        /// Toast id.
        toast: Id,
        /// Action id.
        action: Id,
    },
    /// A toast expired or was dismissed.
    ToastDismissed(Id),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_are_comparable() {
        let a = UiAction::Clicked(Id::new("save"));
        let b = UiAction::Clicked(Id::new("save"));
        assert_eq!(a, b);
        assert_ne!(a, UiAction::Command(String::from("save")));
        let toggled = UiAction::Toggled {
            id: Id::new("t"),
            value: true,
        };
        assert!(matches!(toggled, UiAction::Toggled { value: true, .. }));
    }
}
