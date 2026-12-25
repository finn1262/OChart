//! OChart Win32/WinRT platform implementation and UI Automation bridge.
//!
//! M0 spike scope: a minimal native window, client-size tracking and input message pump used by
//! the Direct3D 11 and UI primitives feasibility spikes (issues #3 and #4). The production
//! platform contracts and UIA bridge arrive in M1/M3.

mod window;

pub use window::{NativeWindow, WindowError, WindowEvent, WindowOptions};
