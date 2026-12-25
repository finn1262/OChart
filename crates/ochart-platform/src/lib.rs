//! OChart OS service contracts: window, input events, DPI, clipboard, clock, image codec hooks,
//! file dialog options and platform errors.
//!
//! This crate contains pure contracts and data vocabulary only: no Win32, COM, WinRT, UI or
//! rendering code. Implementations live in `ochart-platform-windows` (and, for the UI Automation
//! bridge, in the same backend crate); the UI toolkit and app depend on these contracts only.

#![forbid(unsafe_code)]

mod error;
pub mod event;
pub mod services;
pub mod uia;
pub mod window;

pub use error::{PlatformError, PlatformErrorKind};
pub use event::{
    InputEvent, Key, Modifiers, MouseButton, WHEEL_PIXELS_PER_NOTCH, WHEEL_UNITS_PER_NOTCH,
};
pub use services::{Clipboard, Clock, FileDialogOptions, FileFilter, ImageCodec, ImageData};
pub use uia::{UiaAction, UiaActionRequest, UiaNode, UiaRect, UiaRole, UiaTree, UiaTreeError};
pub use window::{Cursor, PlatformWindow, WindowOptions};

#[cfg(test)]
mod tests;
