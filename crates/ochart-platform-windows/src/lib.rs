//! OChart Win32/WinRT platform backend.
//!
//! Implements the `ochart-platform` contracts on Windows:
//!
//! * [`WindowsWindow`] - native window with per-monitor DPI awareness v2 and a full Win32 input
//!   pump (keyboard, text input, mouse, wheel, focus, resize, close, DPI changes, minimum size,
//!   cursor shapes). [`NativeWindow`], [`WindowEvent`] and [`WindowError`] keep the M0 spike A
//!   API compiling.
//! * [`WindowsClipboard`] - Unicode clipboard text.
//! * [`WicCodec`] - WIC PNG (via `ImageCodec`) and BMP encode/decode.
//! * [`SystemClock`] - wall clock.
//! * [`protect_secret`] / [`unprotect_secret`] - DPAPI secret protection.
//! * [`open_file_dialog`] / [`save_file_dialog`] - `comdlg32` file dialogs.
//! * [`show_notification`] - shell balloon notification with WinRT toast and message-box fallback.
//! * [`app_data_dir`] / [`ensure_app_data_dir`] - `%LOCALAPPDATA%\OChart`.
//! * [`beep`] - system notification sound.
//! * [`UiaBridge`] - Windows UI Automation server provider bridge over a plain
//!   [`ochart_platform::uia::UiaTree`].
//! * [`attach_parent_console`] - console attach + standard-handle repair for the GUI-subsystem
//!   release executable's CLI modes.
//! * [`process_memory_counters`] / [`process_working_set_bytes`] - current/peak process memory
//!   for diagnostics and the app-level benchmark.
//!
//! All `windows` crate usage (Win32, COM, WIC, WinRT) stays inside this crate.

mod clipboard;
mod clock;
mod console;
mod dialogs;
mod dpapi;
mod input;
mod notifications;
mod paths;
mod process;
mod uia;
mod wic;
mod window;

pub use clipboard::WindowsClipboard;
pub use clock::SystemClock;
pub use console::attach_parent_console;
pub use dialogs::{open_file_dialog, save_file_dialog};
pub use dpapi::{protect_secret, unprotect_secret};
pub use notifications::show_notification;
pub use ochart_platform::uia::{
    UiaAction, UiaActionRequest, UiaNode, UiaRect, UiaRole, UiaTree, UiaTreeError,
};
pub use ochart_platform::{
    Cursor, InputEvent, Key, Modifiers, MouseButton, PlatformError, PlatformErrorKind,
    PlatformWindow, WindowOptions,
};
pub use paths::{app_data_dir, ensure_app_data_dir};
pub use process::{ProcessMemory, process_memory_counters, process_working_set_bytes};
pub use uia::UiaBridge;
pub use wic::WicCodec;
pub use window::{NativeWindow, WindowError, WindowEvent, WindowsWindow};

/// Plays the standard system notification sound (`MessageBeep(MB_OK)`).
///
/// # Errors
///
/// Returns [`PlatformError`] when the system sound could not be played.
pub fn beep() -> Result<(), PlatformError> {
    // SAFETY: MessageBeep takes a constant sound type and no pointers.
    unsafe {
        windows::Win32::System::Diagnostics::Debug::MessageBeep(
            windows::Win32::UI::WindowsAndMessaging::MB_OK,
        )
    }
    .map_err(|error| PlatformError::windows(&error))
}

#[cfg(test)]
mod tests;
