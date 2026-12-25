//! Window options, cursor vocabulary and the platform window trait.

use crate::event::InputEvent;

/// Mouse cursor shape requested for a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Cursor {
    /// Standard arrow pointer.
    #[default]
    Arrow,
    /// Text insertion I-beam.
    IBeam,
    /// Crosshair for precise picking.
    Crosshair,
    /// Hand pointer for clickable elements.
    Hand,
    /// Horizontal resize arrows (splitter, column border).
    SizeHorizontal,
    /// Vertical resize arrows (splitter, row border).
    SizeVertical,
    /// Four-way move arrows.
    SizeAll,
    /// Busy/wait indicator.
    Wait,
    /// Operation not allowed indicator.
    NotAllowed,
}

/// Options for creating a native window. Sizes are in physical pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowOptions {
    /// Window title shown in the title bar or task switcher.
    pub title: String,
    /// Requested client width in physical pixels.
    pub width: u32,
    /// Requested client height in physical pixels.
    pub height: u32,
    /// When true, creates a borderless popup window sized exactly to the client area.
    pub borderless: bool,
    /// Optional minimum client size `(width, height)` in physical pixels.
    pub min_size: Option<(u32, u32)>,
}

impl WindowOptions {
    /// Creates options for an overlapped window with a title bar and borders.
    pub fn overlapped(title: impl Into<String>, width: u32, height: u32) -> Self {
        Self {
            title: title.into(),
            width,
            height,
            borderless: false,
            min_size: None,
        }
    }

    /// Creates options for a borderless popup window sized exactly to the requested client area.
    pub fn popup(title: impl Into<String>, width: u32, height: u32) -> Self {
        Self {
            title: title.into(),
            width,
            height,
            borderless: true,
            min_size: None,
        }
    }

    /// Sets a minimum client size in physical pixels.
    pub fn with_min_size(mut self, width: u32, height: u32) -> Self {
        self.min_size = Some((width, height));
        self
    }
}

/// OS window contract used by the app and UI toolkit. No Win32 types cross this boundary.
///
/// Implementations are single-threaded and must be created and used on the same UI thread.
pub trait PlatformWindow {
    /// Current client area size in physical pixels.
    fn client_size(&self) -> (u32, u32);

    /// DPI scale factor of the window's current monitor (1.0 at 96 DPI, 1.5 at 144 DPI).
    fn dpi_scale(&self) -> f32;

    /// Opaque native window handle so GPU backends can create a swap chain without leaking OS
    /// types into safe crates.
    fn raw_handle(&self) -> isize;

    /// Changes the window title.
    fn set_title(&self, title: &str);

    /// Schedules a repaint of the whole client area.
    fn request_redraw(&self);

    /// Translates and dispatches all pending OS messages, returning translated input events in
    /// arrival order.
    fn pump_events(&mut self) -> Vec<InputEvent>;

    /// Sets the mouse cursor shape for the window's client area.
    fn set_cursor(&mut self, cursor: Cursor);
}
