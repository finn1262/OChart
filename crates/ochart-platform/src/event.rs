//! Input event vocabulary shared by the Win32 backend, the UI toolkit and the app.

/// Keyboard modifiers held at the time of an input event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers {
    /// Shift key.
    pub shift: bool,
    /// Control key.
    pub ctrl: bool,
    /// Alt (menu) key.
    pub alt: bool,
}

impl Modifiers {
    /// No modifiers held.
    pub const NONE: Self = Self {
        shift: false,
        ctrl: false,
        alt: false,
    };

    /// Creates modifiers from individual flags.
    pub const fn new(shift: bool, ctrl: bool, alt: bool) -> Self {
        Self { shift, ctrl, alt }
    }

    /// Returns a copy with Shift set.
    pub const fn with_shift(self) -> Self {
        Self {
            shift: true,
            ..self
        }
    }

    /// Returns a copy with Ctrl set.
    pub const fn with_ctrl(self) -> Self {
        Self { ctrl: true, ..self }
    }

    /// Returns a copy with Alt set.
    pub const fn with_alt(self) -> Self {
        Self { alt: true, ..self }
    }

    /// Returns `true` when no modifier is held.
    pub const fn is_empty(self) -> bool {
        !self.shift && !self.ctrl && !self.alt
    }
}

/// Mouse button identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    /// Primary (left) button.
    Left,
    /// Secondary (right) button.
    Right,
    /// Middle (wheel) button.
    Middle,
}

/// Logical key identifier.
///
/// Named keys cover navigation, editing and function keys. Printable keys use
/// [`Key::Char`], which carries the produced character lowercased on key press (see
/// [`Key::from_char`]); the exact typed characters, including shifted and non-ASCII input, arrive
/// separately through [`InputEvent::TextInput`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// Escape key.
    Escape,
    /// Enter/Return key.
    Enter,
    /// Tab key.
    Tab,
    /// Backspace key.
    Backspace,
    /// Delete key.
    Delete,
    /// Insert key.
    Insert,
    /// Left arrow key.
    Left,
    /// Right arrow key.
    Right,
    /// Up arrow key.
    Up,
    /// Down arrow key.
    Down,
    /// Home key.
    Home,
    /// End key.
    End,
    /// Page Up key.
    PageUp,
    /// Page Down key.
    PageDown,
    /// Space bar.
    Space,
    /// F1 function key.
    F1,
    /// F2 function key.
    F2,
    /// F3 function key.
    F3,
    /// F4 function key.
    F4,
    /// F5 function key.
    F5,
    /// F6 function key.
    F6,
    /// F7 function key.
    F7,
    /// F8 function key.
    F8,
    /// F9 function key.
    F9,
    /// F10 function key.
    F10,
    /// F11 function key.
    F11,
    /// F12 function key.
    F12,
    /// A printable key, carrying its produced character lowercased when cased.
    Char(char),
}

impl Key {
    /// Maps a produced character to a logical key: `' '` becomes [`Key::Space`] and cased
    /// characters are lowercased when their lowercase form is a single character (so `'A'` and
    /// `'a'` both map to `Key::Char('a')`). Control characters are returned unchanged as
    /// `Key::Char`.
    pub fn from_char(character: char) -> Self {
        if character == ' ' {
            return Self::Space;
        }
        let mut lowercase = character.to_lowercase();
        match (lowercase.next(), lowercase.next()) {
            (Some(single), None) => Self::Char(single),
            _ => Self::Char(character),
        }
    }

    /// Returns the character carried by [`Key::Char`], `' '` for [`Key::Space`], or `None` for
    /// named keys.
    pub const fn char(self) -> Option<char> {
        match self {
            Self::Char(character) => Some(character),
            Self::Space => Some(' '),
            _ => None,
        }
    }
}

/// Translated window, keyboard, pointer and DPI events.
#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    /// Client area size changed, in physical pixels. May be `0x0` while minimised.
    Resize {
        /// New client width in physical pixels.
        width: u32,
        /// New client height in physical pixels.
        height: u32,
    },
    /// The user requested to close the window (title bar button, Alt+F4, taskbar close).
    CloseRequested,
    /// The window gained (`true`) or lost (`false`) keyboard focus.
    Focused(bool),
    /// A key was pressed. `repeat` is `true` for auto-repeat events after the first press.
    KeyDown {
        /// Logical key identifier.
        key: Key,
        /// Modifiers held at the time of the event.
        modifiers: Modifiers,
        /// Whether this is an auto-repeat.
        repeat: bool,
    },
    /// A key was released.
    KeyUp {
        /// Logical key identifier.
        key: Key,
        /// Modifiers held at the time of the event.
        modifiers: Modifiers,
    },
    /// The set of held keyboard modifiers changed because a modifier key (Shift, Ctrl or Alt)
    /// was pressed or released.
    ///
    /// Emitted for modifier-only transitions so views can react immediately (for example a
    /// drawing tool returning to free movement the moment Ctrl is released) without waiting for
    /// the next pointer move. Pointer and key events still carry their own `modifiers`
    /// snapshot of the state at the time of the event.
    ModifiersChanged(Modifiers),
    /// Committed text input (printable characters only; control characters are never included).
    TextInput(String),
    /// The pointer moved. Coordinates are physical client pixels.
    MouseMove {
        /// Client x coordinate in physical pixels.
        x: f32,
        /// Client y coordinate in physical pixels.
        y: f32,
    },
    /// The pointer left the client area of the window.
    ///
    /// Emitted once after `TrackMouseEvent`/`WM_MOUSELEAVE` reports that the cursor left the
    /// client area; `MouseMove` events resume when the pointer re-enters. Views use it to clear
    /// hover state (for example a chart crosshair and its readouts) that would otherwise stay
    /// stale while the pointer is outside the window.
    MouseLeave,
    /// A mouse button was pressed. Coordinates are physical client pixels.
    MouseDown {
        /// Button that was pressed.
        button: MouseButton,
        /// Client x coordinate in physical pixels.
        x: f32,
        /// Client y coordinate in physical pixels.
        y: f32,
        /// Modifiers held at the time of the event.
        modifiers: Modifiers,
    },
    /// A mouse button was released. Coordinates are physical client pixels.
    MouseUp {
        /// Button that was released.
        button: MouseButton,
        /// Client x coordinate in physical pixels.
        x: f32,
        /// Client y coordinate in physical pixels.
        y: f32,
        /// Modifiers held at the time of the event.
        modifiers: Modifiers,
    },
    /// The mouse wheel scrolled. Deltas are converted from raw wheel ticks to logical pixels
    /// (one 120-unit notch is [`WHEEL_PIXELS_PER_NOTCH`] logical pixels). Positive `delta_y`
    /// means the wheel rotated away from the user (up / zoom in); positive `delta_x` means the
    /// wheel tilted right. Coordinates are physical client pixels.
    Wheel {
        /// Client x coordinate in physical pixels.
        x: f32,
        /// Client y coordinate in physical pixels.
        y: f32,
        /// Horizontal scroll delta in logical pixels (positive = right).
        delta_x: f32,
        /// Vertical scroll delta in logical pixels (positive = up/away, zoom in).
        delta_y: f32,
        /// Modifiers held at the time of the event.
        modifiers: Modifiers,
    },
    /// The window moved to a monitor with a different DPI scale.
    DpiChanged {
        /// New scale factor relative to 96 DPI (1.0 = 100%, 1.5 = 150%).
        scale: f32,
    },
}

/// Logical pixels produced by one standard 120-unit wheel notch.
pub const WHEEL_PIXELS_PER_NOTCH: f32 = 60.0;

/// Raw Win32 wheel units per standard notch.
pub const WHEEL_UNITS_PER_NOTCH: f32 = 120.0;
