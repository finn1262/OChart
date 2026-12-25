//! Minimal Win32 window wrapper for the M0 feasibility spikes.
//!
//! Win32 types stay inside this module; the rest of the workspace sees only an opaque raw handle
//! (`isize`) and translated input events.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;

use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, PAINTSTRUCT, ScreenToClient, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, GWLP_USERDATA, GetClientRect, GetSystemMetrics, GetWindowLongPtrW, IDC_ARROW,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, RegisterClassExW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE,
    WM_NCDESTROY, WM_PAINT, WM_SIZE, WNDCLASSEXW, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

const CLASS_NAME: PCWSTR = w!("OChartSpikeWindow");
const LEFT_BUTTON_MASK: usize = 0x0001;

type EventQueue = RefCell<VecDeque<WindowEvent>>;

/// Errors returned when creating or querying the native window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowError {
    message: String,
}

impl WindowError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// Human-readable error description.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for WindowError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for WindowError {}

/// Options for creating a native window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowOptions {
    /// Window title shown in the title bar or task switcher.
    pub title: String,
    /// Requested client width in physical pixels.
    pub width: u32,
    /// Requested client height in physical pixels.
    pub height: u32,
    /// When true, creates a borderless popup positioned at the top-left of the primary monitor.
    pub popup: bool,
}

impl WindowOptions {
    /// Creates options for an overlapped window with a title bar and borders.
    pub fn overlapped(title: impl Into<String>, width: u32, height: u32) -> Self {
        Self {
            title: title.into(),
            width,
            height,
            popup: false,
        }
    }

    /// Creates options for a borderless popup window sized exactly to the requested client area.
    pub fn popup(title: impl Into<String>, width: u32, height: u32) -> Self {
        Self {
            title: title.into(),
            width,
            height,
            popup: true,
        }
    }
}

/// Input and window events translated from Win32 messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowEvent {
    /// Client area size changed, in physical pixels.
    Resize {
        /// New client width.
        width: u32,
        /// New client height.
        height: u32,
    },
    /// Mouse wheel scrolled; positive delta scrolls up/zooms in. Coordinates are client pixels.
    Wheel {
        /// Raw wheel delta (120 per notch).
        delta: i32,
        /// Client x coordinate of the pointer.
        x: i32,
        /// Client y coordinate of the pointer.
        y: i32,
    },
    /// Left mouse button pressed inside the client area.
    PointerDown {
        /// Client x coordinate.
        x: i32,
        /// Client y coordinate.
        y: i32,
    },
    /// Pointer moved over the client area.
    PointerMove {
        /// Client x coordinate.
        x: i32,
        /// Client y coordinate.
        y: i32,
        /// Whether the left mouse button is currently down.
        left_button: bool,
    },
    /// Left mouse button released.
    PointerUp {
        /// Client x coordinate.
        x: i32,
        /// Client y coordinate.
        y: i32,
    },
    /// Key pressed; value is a Win32 virtual-key code.
    KeyDown {
        /// Win32 virtual-key code.
        key: u16,
    },
    /// The user requested that the window close.
    CloseRequested,
}

/// Minimal native window with a polling message pump.
///
/// The window is created on the calling thread and must be used from that UI thread only.
pub struct NativeWindow {
    hwnd: HWND,
    events: Rc<EventQueue>,
    width: u32,
    height: u32,
    dpi_scale: f32,
}

impl NativeWindow {
    /// Creates and shows a native window.
    pub fn create(options: &WindowOptions) -> Result<Self, WindowError> {
        if options.width == 0 || options.height == 0 {
            return Err(WindowError::new("window dimensions must be non-zero"));
        }
        if options.width > 16_384 || options.height > 16_384 {
            return Err(WindowError::new(
                "window dimensions exceed the 16384 pixel limit",
            ));
        }

        // Per-monitor DPI awareness keeps client pixels equal to physical pixels for the spike.
        // SAFETY: SetProcessDpiAwarenessContext takes a constant context handle. Failure (for
        // example when the host already set awareness) is non-fatal and ignored.
        let _ =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

        // SAFETY: GetModuleHandleW(None) returns the handle of the current executable.
        let module = unsafe { GetModuleHandleW(None) }
            .map_err(|error| WindowError::new(format!("GetModuleHandleW failed: {error}")))?;
        let instance = HINSTANCE(module.0);

        // SAFETY: LoadCursorW with a null instance and IDC_ARROW loads the shared system arrow.
        let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }
            .map_err(|error| WindowError::new(format!("LoadCursorW failed: {error}")))?;

        let class = WNDCLASSEXW {
            cbSize: u32::try_from(std::mem::size_of::<WNDCLASSEXW>())
                .map_err(|_| WindowError::new("WNDCLASSEXW size overflow"))?,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: Default::default(),
            hCursor: cursor,
            hbrBackground: Default::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: CLASS_NAME,
            hIconSm: Default::default(),
        };
        // SAFETY: The WNDCLASSEXW is fully initialized and its class name is a static wide string.
        let atom = unsafe { RegisterClassExW(&class) };
        if atom == 0 {
            // SAFETY: GetLastError reads the calling thread's last Win32 error.
            let last_error = unsafe { GetLastError() };
            if last_error != ERROR_CLASS_ALREADY_EXISTS {
                return Err(WindowError::new(format!(
                    "RegisterClassExW failed: {last_error:?}"
                )));
            }
        }

        let base_style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
        let (style, outer_width, outer_height) = if options.popup {
            (WS_POPUP | WS_VISIBLE, options.width, options.height)
        } else {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: i32::try_from(options.width)
                    .map_err(|_| WindowError::new("window width out of range"))?,
                bottom: i32::try_from(options.height)
                    .map_err(|_| WindowError::new("window height out of range"))?,
            };
            // SAFETY: rect is a valid in/out RECT; false/zero args request menu-free client sizing.
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::AdjustWindowRectEx(
                    &mut rect,
                    base_style,
                    false,
                    Default::default(),
                )
            }
            .map_err(|error| WindowError::new(format!("AdjustWindowRectEx failed: {error}")))?;
            (
                base_style,
                u32::try_from(rect.right - rect.left).unwrap_or(options.width),
                u32::try_from(rect.bottom - rect.top).unwrap_or(options.height),
            )
        };

        // SAFETY: GetSystemMetrics reads primary-monitor dimensions and needs no pointers.
        let (screen_width, screen_height) =
            unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        let outer_width_i = i32::try_from(outer_width).unwrap_or(i32::MAX);
        let outer_height_i = i32::try_from(outer_height).unwrap_or(i32::MAX);
        let (x, y) = if options.popup {
            (0, 0)
        } else {
            (
                (screen_width.saturating_sub(outer_width_i) / 2).max(0),
                (screen_height.saturating_sub(outer_height_i) / 2).max(0),
            )
        };

        let title: Vec<u16> = options
            .title
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let events: Rc<EventQueue> = Rc::new(RefCell::new(VecDeque::new()));
        let events_ptr = Rc::as_ptr(&events).cast_mut().cast::<std::ffi::c_void>();

        // SAFETY: Class name and title are null-terminated static/owned wide strings that outlive
        // the call; events_ptr points to an Rc allocation kept alive by the returned window.
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                CLASS_NAME,
                PCWSTR(title.as_ptr()),
                style,
                x,
                y,
                outer_width_i,
                outer_height_i,
                None,
                None,
                Some(instance),
                Some(events_ptr),
            )
        }
        .map_err(|error| WindowError::new(format!("CreateWindowExW failed: {error}")))?;

        // SAFETY: hwnd was just created; events_ptr is the pointer stored in GWLP_USERDATA. The
        // queue is an Rc allocation independent of the NativeWindow struct, so the raw pointer
        // remains valid while this window owns a clone of the Rc.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&events) as isize) };

        // SAFETY: hwnd is a valid window handle.
        let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
        // SAFETY: hwnd is a valid window handle; UpdateWindow only triggers a WM_PAINT.
        let _ = unsafe { UpdateWindow(hwnd) };

        let mut window = Self {
            hwnd,
            events,
            width: options.width,
            height: options.height,
            dpi_scale: 1.0,
        };
        let (width, height) = window.query_client_size();
        window.width = width;
        window.height = height;
        // SAFETY: hwnd is valid for the lifetime of this window.
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        window.dpi_scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        Ok(window)
    }

    /// Raw window handle as an `isize` so other backend crates can consume it without Win32 types
    /// leaking into safe crates.
    pub fn raw_handle(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// Current client area size in physical pixels.
    pub fn client_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// DPI scale factor for the window's monitor (1.0 at 96 DPI, 1.5 at 144 DPI).
    pub fn dpi_scale(&self) -> f32 {
        self.dpi_scale
    }

    /// Translates and dispatches all pending Win32 messages, returning the events produced.
    pub fn pump_events(&mut self) -> Vec<WindowEvent> {
        let mut message = MSG::default();
        loop {
            // SAFETY: message is a valid out pointer for PeekMessageW; PM_REMOVE removes the
            // message, and a null hwnd filter receives all thread messages.
            let has_message = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) };
            if !has_message.as_bool() {
                break;
            }
            // SAFETY: message was populated by PeekMessageW and is valid for DispatchMessageW.
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }

        let mut events = self.events.borrow_mut();
        let mut collected = Vec::with_capacity(events.len());
        collected.extend(events.drain(..));
        if collected
            .iter()
            .any(|event| matches!(event, WindowEvent::Resize { .. }))
        {
            // Keep the real client size, including 0x0 while minimized, so callers can skip
            // presenting and avoid spinning on an unchanged non-zero size.
            let (width, height) = self.query_client_size();
            self.width = width;
            self.height = height;
        }
        collected
    }

    fn query_client_size(&self) -> (u32, u32) {
        let mut rect = RECT::default();
        // SAFETY: hwnd is valid and rect is a valid out pointer for GetClientRect.
        if unsafe { GetClientRect(self.hwnd, &mut rect) }.is_ok() {
            let width = u32::try_from(rect.right - rect.left).unwrap_or(0);
            let height = u32::try_from(rect.bottom - rect.top).unwrap_or(0);
            (width, height)
        } else {
            (self.width, self.height)
        }
    }
}

impl Drop for NativeWindow {
    fn drop(&mut self) {
        // SAFETY: hwnd is a valid window created by this struct; DestroyWindow is safe to call
        // once, and the event queue Rc outlives any messages sent during destruction.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

fn push_event(ptr: *const EventQueue, event: WindowEvent) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: ptr came from an Rc<EventQueue> kept alive by the window; the RefCell is only
    // borrowed briefly to append one event.
    if let Ok(mut queue) = unsafe { &*ptr }.try_borrow_mut() {
        queue.push_back(event);
    }
}

fn low_word(value: LPARAM) -> i32 {
    (value.0 & 0xffff) as u16 as i16 as i32
}

fn high_word(value: LPARAM) -> i32 {
    ((value.0 >> 16) & 0xffff) as u16 as i16 as i32
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: For WM_NCCREATE lparam is a valid CREATESTRUCTW pointer provided by Windows.
        let create = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        // SAFETY: Store the event queue pointer in the window's user-data slot.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
        // SAFETY: DefWindowProcW handles default non-client creation processing.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: GWLP_USERDATA returns either zero or the queue pointer installed above.
    let queue = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const EventQueue;
    match msg {
        WM_SIZE => {
            let width = (lparam.0 & 0xffff) as u32;
            let height = ((lparam.0 >> 16) & 0xffff) as u32;
            push_event(queue, WindowEvent::Resize { width, height });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = i32::from(((wparam.0 >> 16) & 0xffff) as u16 as i16);
            let mut point = POINT {
                x: low_word(lparam),
                y: high_word(lparam),
            };
            // SAFETY: point is a valid in/out POINT and hwnd is valid.
            let _ = unsafe { ScreenToClient(hwnd, &mut point) };
            push_event(
                queue,
                WindowEvent::Wheel {
                    delta,
                    x: point.x,
                    y: point.y,
                },
            );
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            // SAFETY: SetCapture captures mouse input for a valid window handle.
            unsafe { SetCapture(hwnd) };
            push_event(
                queue,
                WindowEvent::PointerDown {
                    x: low_word(lparam),
                    y: high_word(lparam),
                },
            );
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            push_event(
                queue,
                WindowEvent::PointerMove {
                    x: low_word(lparam),
                    y: high_word(lparam),
                    left_button: (wparam.0 & LEFT_BUTTON_MASK) != 0,
                },
            );
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            // SAFETY: ReleaseCapture releases the mouse capture taken on button down.
            let _ = unsafe { ReleaseCapture() };
            push_event(
                queue,
                WindowEvent::PointerUp {
                    x: low_word(lparam),
                    y: high_word(lparam),
                },
            );
            LRESULT(0)
        }
        WM_KEYDOWN => {
            push_event(
                queue,
                WindowEvent::KeyDown {
                    key: wparam.0 as u16,
                },
            );
            LRESULT(0)
        }
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            // SAFETY: paint is a valid out pointer; both calls are paired for this WM_PAINT.
            unsafe {
                let _ = BeginPaint(hwnd, &mut paint);
                let _ = EndPaint(hwnd, &paint);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_CLOSE => {
            push_event(queue, WindowEvent::CloseRequested);
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        WM_NCDESTROY => {
            // SAFETY: Clear the user-data slot before the window is gone.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            // SAFETY: Default processing for WM_NCDESTROY.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => {
            // SAFETY: Default processing for messages not handled by the spike window.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}
