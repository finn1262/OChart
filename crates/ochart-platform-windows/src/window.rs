//! Native Win32 window implementation: full input pump and the M0 spike A `NativeWindow` facade.
//!
//! Win32 types stay inside this module; the rest of the workspace sees only an opaque raw handle
//! (`isize`), the `ochart-platform` event vocabulary and [`PlatformWindow`]. The window is created
//! with per-monitor DPI awareness v2 so client coordinates are always physical pixels.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::fmt;
use std::rc::Rc;

use ochart_platform::PlatformError;
use ochart_platform::event::{
    InputEvent, Key, Modifiers, MouseButton, WHEEL_PIXELS_PER_NOTCH, WHEEL_UNITS_PER_NOTCH,
};
use ochart_platform::window::{Cursor, PlatformWindow, WindowOptions};
use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT, ScreenToClient, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, GWLP_USERDATA, GetClientRect, GetSystemMetrics, GetWindowLongPtrW,
    GetWindowRect, HCURSOR, HTCLIENT, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_NO,
    IDC_SIZEALL, IDC_SIZENS, IDC_SIZEWE, IDC_WAIT, LoadCursorW, MINMAXINFO, MSG, PM_REMOVE,
    PeekMessageW, RegisterClassExW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, SWP_NOACTIVATE,
    SWP_NOZORDER, SetCursor, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    TranslateMessage, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_GETOBJECT, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SETFOCUS,
    WM_SIZE, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

use crate::input;

const CLASS_NAME: PCWSTR = w!("OChartWindow");
/// Class name text matching CLASS_NAME; the UI Automation bridge checks it before attaching.
pub(crate) const CLASS_NAME_TEXT: &str = "OChartWindow";
const MAX_WINDOW_SIDE: u32 = 16_384;
const LEGACY_VK_ESCAPE: u16 = 0x1B;
/// `WM_MOUSELEAVE` (0x02A3): posted once by the system after `TrackMouseEvent(TME_LEAVE)` when
/// the pointer leaves the client area. Defined locally because it lives in the `Win32_UI_Controls`
/// binding feature, which this crate does not enable.
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Errors returned when creating or querying the legacy native window.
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

/// Input and window events translated from Win32 messages (M0 spike A vocabulary).
///
/// Kept for `apps/ochart/src/spike_a.rs`; new code uses [`InputEvent`] from `ochart-platform`.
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

/// State shared between a [`WindowsWindow`] and its window procedure.
struct WindowShared {
    events: RefCell<VecDeque<InputEvent>>,
    min_size: Cell<Option<(u32, u32)>>,
    cursor: Cell<Cursor>,
    pending_high_surrogate: Cell<Option<u16>>,
    /// True while a `TrackMouseEvent(TME_LEAVE)` request is armed for the next `WM_MOUSELEAVE`.
    tracking_mouse_leave: Cell<bool>,
}

impl WindowShared {
    fn new(min_size: Option<(u32, u32)>) -> Self {
        Self {
            events: RefCell::new(VecDeque::new()),
            min_size: Cell::new(min_size),
            cursor: Cell::new(Cursor::Arrow),
            pending_high_surrogate: Cell::new(None),
            tracking_mouse_leave: Cell::new(false),
        }
    }

    fn push(&self, event: InputEvent) {
        if let Ok(mut queue) = self.events.try_borrow_mut() {
            queue.push_back(event);
        }
    }

    /// Appends printable text, merging with a directly preceding text event so rapid typing
    /// produces one `TextInput` per run of characters.
    fn push_text(&self, character: char) {
        let Ok(mut queue) = self.events.try_borrow_mut() else {
            return;
        };
        if let Some(InputEvent::TextInput(existing)) = queue.back_mut() {
            existing.push(character);
        } else {
            queue.push_back(InputEvent::TextInput(character.to_string()));
        }
    }

    /// Decodes one `WM_CHAR` UTF-16 code unit, combining surrogate pairs and suppressing control
    /// characters (Enter, Tab, Backspace, Escape, ... arrive as key events instead).
    fn handle_char(&self, unit: u16) {
        if let Some(high) = self.pending_high_surrogate.take()
            && (0xDC00..=0xDFFF).contains(&unit)
        {
            let codepoint =
                0x1_0000 + ((u32::from(high - 0xD800)) << 10) + u32::from(unit - 0xDC00);
            if let Some(character) = char::from_u32(codepoint) {
                self.push_text(character);
            }
            return;
        }
        // An unpaired high surrogate is dropped and the current unit is processed normally.
        if (0xD800..=0xDBFF).contains(&unit) {
            self.pending_high_surrogate.set(Some(unit));
            return;
        }
        if (0xDC00..=0xDFFF).contains(&unit) {
            return;
        }
        if unit < 0x20 || unit == 0x7F {
            return;
        }
        if let Some(character) = char::from_u32(u32::from(unit)) {
            self.push_text(character);
        }
    }
}

fn load_cursor(cursor: Cursor) -> Option<HCURSOR> {
    let identifier = match cursor {
        Cursor::Arrow => IDC_ARROW,
        Cursor::IBeam => IDC_IBEAM,
        Cursor::Crosshair => IDC_CROSS,
        Cursor::Hand => IDC_HAND,
        Cursor::SizeHorizontal => IDC_SIZEWE,
        Cursor::SizeVertical => IDC_SIZENS,
        Cursor::SizeAll => IDC_SIZEALL,
        Cursor::Wait => IDC_WAIT,
        Cursor::NotAllowed => IDC_NO,
    };
    // SAFETY: LoadCursorW with a null instance and a system IDC_* constant loads a shared cursor.
    unsafe { LoadCursorW(None, identifier) }.ok()
}

/// Native Win32 window with a polling message pump.
///
/// The window is created on the calling thread and must be created, pumped, and dropped on that
/// same UI thread (it is intentionally `!Send`).
pub struct WindowsWindow {
    hwnd: HWND,
    shared: Rc<WindowShared>,
    width: u32,
    height: u32,
    dpi_scale: f32,
}

impl WindowsWindow {
    /// Creates and shows the window described by `options`.
    ///
    /// Requests per-monitor DPI awareness v2 for the process (ignored when the host process
    /// already set awareness) and sizes the window in physical pixels.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the dimensions are invalid or Win32 window creation fails.
    pub fn create(options: &WindowOptions) -> Result<Self, PlatformError> {
        if options.width == 0 || options.height == 0 {
            return Err(PlatformError::invalid_argument(
                "window dimensions must be non-zero",
            ));
        }
        let requested_width = match options.min_size {
            Some((min_width, _)) => options.width.max(min_width),
            None => options.width,
        };
        let requested_height = match options.min_size {
            Some((_, min_height)) => options.height.max(min_height),
            None => options.height,
        };
        if requested_width > MAX_WINDOW_SIDE || requested_height > MAX_WINDOW_SIDE {
            return Err(PlatformError::invalid_argument(format!(
                "window dimensions exceed the {MAX_WINDOW_SIDE} pixel limit"
            )));
        }

        // Per-monitor DPI awareness v2 keeps client pixels equal to physical pixels and delivers
        // WM_DPICHANGED when the window moves between monitors with different scaling.
        // SAFETY: SetProcessDpiAwarenessContext takes a constant context handle; failure (for
        // example when the host process already set awareness) is non-fatal and ignored.
        let _ =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

        // SAFETY: GetModuleHandleW(None) returns the handle of the current executable.
        let module =
            unsafe { GetModuleHandleW(None) }.map_err(|error| PlatformError::windows(&error))?;
        let instance = HINSTANCE(module.0);

        // SAFETY: LoadCursorW with a null instance and IDC_ARROW loads the shared system arrow.
        let class_cursor = unsafe { LoadCursorW(None, IDC_ARROW) }
            .map_err(|error| PlatformError::windows(&error))?;

        let class = WNDCLASSEXW {
            cbSize: u32::try_from(std::mem::size_of::<WNDCLASSEXW>())
                .map_err(|_| PlatformError::invalid_argument("WNDCLASSEXW size overflow"))?,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: Default::default(),
            hCursor: class_cursor,
            hbrBackground: Default::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: CLASS_NAME,
            hIconSm: Default::default(),
        };
        // SAFETY: the WNDCLASSEXW is fully initialised and its class name is a static wide string.
        let atom = unsafe { RegisterClassExW(&class) };
        if atom == 0 {
            // SAFETY: GetLastError reads the calling thread's last Win32 error.
            let last_error = unsafe { GetLastError() };
            if last_error != ERROR_CLASS_ALREADY_EXISTS {
                return Err(PlatformError::new(
                    ochart_platform::PlatformErrorKind::Windows,
                    format!("RegisterClassExW failed: {last_error:?}"),
                ));
            }
        }

        let overlapped_style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
        let (style, outer_width, outer_height) = if options.borderless {
            (WS_POPUP | WS_VISIBLE, requested_width, requested_height)
        } else {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: i32::try_from(requested_width)
                    .map_err(|_| PlatformError::invalid_argument("window width out of range"))?,
                bottom: i32::try_from(requested_height)
                    .map_err(|_| PlatformError::invalid_argument("window height out of range"))?,
            };
            // SAFETY: rect is a valid in/out RECT; false/zero args request menu-free client sizing.
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::AdjustWindowRectEx(
                    &mut rect,
                    overlapped_style,
                    false,
                    Default::default(),
                )
            }
            .map_err(|error| PlatformError::windows(&error))?;
            (
                overlapped_style,
                u32::try_from(rect.right - rect.left).unwrap_or(requested_width),
                u32::try_from(rect.bottom - rect.top).unwrap_or(requested_height),
            )
        };

        // SAFETY: GetSystemMetrics reads primary-monitor dimensions and needs no pointers.
        let (screen_width, screen_height) =
            unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        let outer_width_i = i32::try_from(outer_width).unwrap_or(i32::MAX);
        let outer_height_i = i32::try_from(outer_height).unwrap_or(i32::MAX);
        let (x, y) = if options.borderless {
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
        let shared = Rc::new(WindowShared::new(options.min_size));
        let shared_ptr = Rc::as_ptr(&shared).cast::<c_void>();

        // SAFETY: class name and title are null-terminated wide strings that outlive the call;
        // shared_ptr points to an Rc allocation kept alive by the returned window.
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
                Some(shared_ptr),
            )
        }
        .map_err(|error| PlatformError::windows(&error))?;

        // SAFETY: hwnd was just created; shared_ptr is the pointer passed through WM_NCCREATE and
        // kept alive by `shared`.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&shared) as isize) };
        // SAFETY: hwnd is a valid window handle.
        let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
        // SAFETY: hwnd is a valid window handle; UpdateWindow only triggers a WM_PAINT.
        let _ = unsafe { UpdateWindow(hwnd) };

        let mut window = Self {
            hwnd,
            shared,
            width: requested_width,
            height: requested_height,
            dpi_scale: 1.0,
        };
        let (width, height) = window.query_client_size();
        window.width = width;
        window.height = height;
        window.dpi_scale = window.query_dpi_scale();
        // Events generated during creation (initial WM_SIZE/WM_SETFOCUS) are left queued so the
        // first pump reports the real initial state.
        Ok(window)
    }

    /// Raw window handle as an `isize` so GPU backends can consume it without Win32 types
    /// leaking into safe crates.
    pub fn raw_handle(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// Current client area size in physical pixels.
    pub fn client_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// DPI scale factor for the window's current monitor (1.0 at 96 DPI, 1.5 at 144 DPI).
    pub fn dpi_scale(&self) -> f32 {
        self.dpi_scale
    }

    /// Translates and dispatches all pending Win32 messages, returning the input events produced.
    pub fn pump_events(&mut self) -> Vec<InputEvent> {
        let mut message = MSG::default();
        loop {
            // SAFETY: message is a valid out pointer for PeekMessageW; PM_REMOVE removes the
            // message, and a null hwnd filter receives all thread messages.
            let has_message = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) };
            if !has_message.as_bool() {
                break;
            }
            // SAFETY: message was populated by PeekMessageW and is valid for TranslateMessage and
            // DispatchMessageW.
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }

        let collected: Vec<InputEvent> = {
            let mut events = self.shared.events.borrow_mut();
            events.drain(..).collect()
        };
        if collected
            .iter()
            .any(|event| matches!(event, InputEvent::Resize { .. }))
        {
            // Keep the real client size, including 0x0 while minimized, so callers can skip
            // presenting and avoid spinning on an unchanged non-zero size.
            let (width, height) = self.query_client_size();
            self.width = width;
            self.height = height;
        }
        if collected
            .iter()
            .any(|event| matches!(event, InputEvent::DpiChanged { .. }))
        {
            self.dpi_scale = self.query_dpi_scale();
        }
        collected
    }

    /// Changes the window title.
    pub fn set_title(&self, title: &str) {
        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: wide is a null-terminated UTF-16 string that outlives the call and hwnd is live.
        let _ = unsafe { SetWindowTextW(self.hwnd, PCWSTR(wide.as_ptr())) };
    }

    /// Schedules a repaint of the whole client area.
    pub fn request_redraw(&self) {
        // SAFETY: hwnd is live; a null rect invalidates the full client area without erasing.
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// Sets the mouse cursor shape for the client area and applies it immediately.
    pub fn set_cursor(&mut self, cursor: Cursor) {
        self.shared.cursor.set(cursor);
        if let Some(handle) = load_cursor(cursor) {
            // SAFETY: handle is a shared system cursor returned by LoadCursorW.
            unsafe { SetCursor(Some(handle)) };
        }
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

    fn query_dpi_scale(&self) -> f32 {
        // SAFETY: hwnd is valid for the lifetime of this window.
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        if dpi == 0 {
            1.0
        } else {
            let scale = dpi as f32 / 96.0;
            if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            }
        }
    }
}

impl PlatformWindow for WindowsWindow {
    fn client_size(&self) -> (u32, u32) {
        WindowsWindow::client_size(self)
    }

    fn dpi_scale(&self) -> f32 {
        WindowsWindow::dpi_scale(self)
    }

    fn raw_handle(&self) -> isize {
        WindowsWindow::raw_handle(self)
    }

    fn set_title(&self, title: &str) {
        WindowsWindow::set_title(self, title);
    }

    fn request_redraw(&self) {
        WindowsWindow::request_redraw(self);
    }

    fn pump_events(&mut self) -> Vec<InputEvent> {
        WindowsWindow::pump_events(self)
    }

    fn set_cursor(&mut self, cursor: Cursor) {
        WindowsWindow::set_cursor(self, cursor);
    }
}

impl Drop for WindowsWindow {
    fn drop(&mut self) {
        // SAFETY: hwnd is a valid window created by this struct; DestroyWindow is safe to call
        // once, and the shared state Rc outlives any messages sent during destruction.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

fn low_word(value: LPARAM) -> i32 {
    (value.0 & 0xffff) as u16 as i16 as i32
}

fn high_word(value: LPARAM) -> i32 {
    ((value.0 >> 16) & 0xffff) as u16 as i16 as i32
}

fn enforce_min_size(hwnd: HWND, shared: &WindowShared, lparam: LPARAM) {
    let Some((min_width, min_height)) = shared.min_size.get() else {
        return;
    };
    if lparam.0 == 0 {
        return;
    }
    let mut window_rect = RECT::default();
    let mut client_rect = RECT::default();
    // SAFETY: hwnd is valid; both out pointers are valid RECTs.
    let measured = unsafe { GetWindowRect(hwnd, &mut window_rect) }.is_ok()
        && unsafe { GetClientRect(hwnd, &mut client_rect) }.is_ok();
    let (frame_width, frame_height) = if measured {
        (
            (window_rect.right - window_rect.left) - (client_rect.right - client_rect.left),
            (window_rect.bottom - window_rect.top) - (client_rect.bottom - client_rect.top),
        )
    } else {
        (0, 0)
    };
    // SAFETY: WM_GETMINMAXINFO lparam is a valid MINMAXINFO pointer that DefWindowProcW has
    // already filled with defaults.
    let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
    let required_width = min_width as i32 + frame_width;
    let required_height = min_height as i32 + frame_height;
    if info.ptMinTrackSize.x < required_width {
        info.ptMinTrackSize.x = required_width;
    }
    if info.ptMinTrackSize.y < required_height {
        info.ptMinTrackSize.y = required_height;
    }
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
        // SAFETY: Store the shared-state pointer in the window's user-data slot.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
        // SAFETY: DefWindowProcW handles default non-client creation processing.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: GWLP_USERDATA returns either zero or the shared-state pointer installed above,
    // which stays alive while the window exists.
    let shared_pointer = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const WindowShared;
    if shared_pointer.is_null() {
        // SAFETY: default processing when no state is attached yet.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: shared_pointer points to the Rc<WindowShared> kept alive by the owning window.
    let shared = unsafe { &*shared_pointer };

    match msg {
        WM_SIZE => {
            let width = (lparam.0 & 0xffff) as u32;
            let height = ((lparam.0 >> 16) & 0xffff) as u32;
            shared.push(InputEvent::Resize { width, height });
            LRESULT(0)
        }
        WM_CLOSE => {
            shared.push(InputEvent::CloseRequested);
            LRESULT(0)
        }
        WM_SETFOCUS => {
            shared.push(InputEvent::Focused(true));
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            shared.push(InputEvent::Focused(false));
            // The window no longer receives key messages, so held modifiers are treated as
            // released (a Ctrl key-up would otherwise never arrive).
            shared.push(InputEvent::ModifiersChanged(Modifiers::NONE));
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = (wparam.0 & 0xffff) as u16;
            let scan = ((lparam.0 >> 16) & 0xff) as u32;
            let repeat = (lparam.0 & (1 << 30)) != 0;
            let modifiers = input::modifiers_after_key(vk, true, input::modifiers_now());
            if input::is_modifier_vk(vk) && !repeat {
                shared.push(InputEvent::ModifiersChanged(modifiers));
            }
            if let Some(key) = input::key_for_vk(vk, scan) {
                shared.push(InputEvent::KeyDown {
                    key,
                    modifiers,
                    repeat,
                });
            }
            if msg == WM_SYSKEYDOWN && vk == input::VK_F4_CODE && modifiers.alt {
                // Let DefWindowProcW turn Alt+F4 into WM_CLOSE -> CloseRequested.
                // SAFETY: default processing of Alt+F4 system key.
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            } else {
                LRESULT(0)
            }
        }
        WM_KEYUP | WM_SYSKEYUP => {
            let vk = (wparam.0 & 0xffff) as u16;
            let scan = ((lparam.0 >> 16) & 0xff) as u32;
            let modifiers = input::modifiers_after_key(vk, false, input::modifiers_now());
            if input::is_modifier_vk(vk) {
                shared.push(InputEvent::ModifiersChanged(modifiers));
            }
            if let Some(key) = input::key_for_vk(vk, scan) {
                shared.push(InputEvent::KeyUp { key, modifiers });
            }
            LRESULT(0)
        }
        WM_CHAR => {
            shared.handle_char((wparam.0 & 0xffff) as u16);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !shared.tracking_mouse_leave.get() {
                // Arm a one-shot WM_MOUSELEAVE for this entry of the pointer into the client
                // area. Tracking is re-armed by the next WM_MOUSEMOVE after each MouseLeave.
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: track is a valid TRACKMOUSEEVENT for the live window handle.
                if unsafe { TrackMouseEvent(&mut track) }.is_ok() {
                    shared.tracking_mouse_leave.set(true);
                }
            }
            shared.push(InputEvent::MouseMove {
                x: low_word(lparam) as f32,
                y: high_word(lparam) as f32,
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            shared.tracking_mouse_leave.set(false);
            shared.push(InputEvent::MouseLeave);
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            // Button messages identify the pressed button by the message id (wParam carries the
            // state of the other buttons, not the button itself).
            let button = match msg {
                WM_RBUTTONDOWN => MouseButton::Right,
                WM_MBUTTONDOWN => MouseButton::Middle,
                _ => MouseButton::Left,
            };
            // SAFETY: SetCapture captures mouse input for a valid window handle.
            unsafe { SetCapture(hwnd) };
            shared.push(InputEvent::MouseDown {
                button,
                x: low_word(lparam) as f32,
                y: high_word(lparam) as f32,
                modifiers: input::modifiers_now(),
            });
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let button = match msg {
                WM_RBUTTONUP => MouseButton::Right,
                WM_MBUTTONUP => MouseButton::Middle,
                _ => MouseButton::Left,
            };
            // SAFETY: ReleaseCapture releases the mouse capture taken on button down.
            let _ = unsafe { ReleaseCapture() };
            shared.push(InputEvent::MouseUp {
                button,
                x: low_word(lparam) as f32,
                y: high_word(lparam) as f32,
                modifiers: input::modifiers_now(),
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let raw_delta = i32::from(((wparam.0 >> 16) & 0xffff) as u16 as i16);
            let delta = input::wheel_delta_logical(raw_delta);
            let mut point = POINT {
                x: low_word(lparam),
                y: high_word(lparam),
            };
            // SAFETY: point is a valid in/out POINT and hwnd is live; wheel coordinates arrive
            // in screen space and are converted to client pixels.
            let _ = unsafe { ScreenToClient(hwnd, &mut point) };
            let (delta_x, delta_y) = if msg == WM_MOUSEWHEEL {
                (0.0, delta)
            } else {
                (delta, 0.0)
            };
            shared.push(InputEvent::Wheel {
                x: point.x as f32,
                y: point.y as f32,
                delta_x,
                delta_y,
                modifiers: input::modifiers_now(),
            });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xffff) as u32;
            let scale = if new_dpi == 0 {
                1.0
            } else {
                new_dpi as f32 / 96.0
            };
            if lparam.0 != 0 {
                // SAFETY: For WM_DPICHANGED lparam is a valid RECT pointer with the suggested
                // window rectangle; apply it as recommended so the window scales with the monitor.
                let suggested = unsafe { &*(lparam.0 as *const RECT) };
                let _ = unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    )
                };
            }
            shared.push(InputEvent::DpiChanged { scale });
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            // SAFETY: default processing fills the MINMAXINFO defaults first.
            let result = unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            enforce_min_size(hwnd, shared, lparam);
            result
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xffff) as u32 == HTCLIENT
                && let Some(cursor) = load_cursor(shared.cursor.get())
            {
                // SAFETY: cursor is a shared system cursor; returning TRUE tells Windows the
                // cursor was set by the window.
                unsafe { SetCursor(Some(cursor)) };
                return LRESULT(1);
            }
            // SAFETY: default processing for non-client cursor handling.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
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
        WM_GETOBJECT => {
            // UI Automation asks for the provider with UiaRootObjectId; an attached UiaBridge
            // answers with UiaReturnRawElementProvider. Every other object id (for example
            // MSAA requests) falls back to DefWindowProcW unchanged.
            if let Some(result) = crate::uia::handle_wm_getobject(hwnd, wparam, lparam) {
                return result;
            }
            // SAFETY: default processing for object requests not handled by the UIA bridge.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DESTROY => LRESULT(0),
        WM_NCDESTROY => {
            // Drop any UIA bridge registration before the handle can be reused by Windows.
            crate::uia::on_window_destroyed(hwnd);
            // SAFETY: Clear the user-data slot before the window is gone.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            // SAFETY: Default processing for WM_NCDESTROY.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => {
            // SAFETY: Default processing for messages not handled by the window.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

/// Legacy M0 spike A window facade over [`WindowsWindow`].
///
/// `apps/ochart/src/spike_a.rs` uses this API (`create`, `raw_handle`, `client_size`,
/// `dpi_scale`, `pump_events` returning [`WindowEvent`]). New code should use [`WindowsWindow`]
/// and `ochart_platform::PlatformWindow`.
pub struct NativeWindow {
    inner: WindowsWindow,
    left_button_down: bool,
}

impl NativeWindow {
    /// Creates and shows a native window.
    ///
    /// # Errors
    ///
    /// Returns [`WindowError`] when creation fails.
    pub fn create(options: &WindowOptions) -> Result<Self, WindowError> {
        WindowsWindow::create(options)
            .map(|inner| Self {
                inner,
                left_button_down: false,
            })
            .map_err(|error| WindowError::new(error.to_string()))
    }

    /// Raw window handle as an `isize`.
    pub fn raw_handle(&self) -> isize {
        self.inner.raw_handle()
    }

    /// Current client area size in physical pixels.
    pub fn client_size(&self) -> (u32, u32) {
        self.inner.client_size()
    }

    /// DPI scale factor for the window's monitor.
    pub fn dpi_scale(&self) -> f32 {
        self.inner.dpi_scale()
    }

    /// Pumps messages and maps the rich input events onto the legacy spike vocabulary.
    pub fn pump_events(&mut self) -> Vec<WindowEvent> {
        let mut legacy = Vec::new();
        for event in self.inner.pump_events() {
            match event {
                InputEvent::Resize { width, height } => {
                    legacy.push(WindowEvent::Resize { width, height });
                }
                InputEvent::CloseRequested => legacy.push(WindowEvent::CloseRequested),
                InputEvent::KeyDown {
                    key: Key::Escape, ..
                } => legacy.push(WindowEvent::KeyDown {
                    key: LEGACY_VK_ESCAPE,
                }),
                InputEvent::Wheel { x, y, delta_y, .. } => legacy.push(WindowEvent::Wheel {
                    delta: (delta_y / WHEEL_PIXELS_PER_NOTCH * WHEEL_UNITS_PER_NOTCH).round()
                        as i32,
                    x: x.round() as i32,
                    y: y.round() as i32,
                }),
                InputEvent::MouseDown {
                    button: MouseButton::Left,
                    x,
                    y,
                    ..
                } => {
                    self.left_button_down = true;
                    legacy.push(WindowEvent::PointerDown {
                        x: x.round() as i32,
                        y: y.round() as i32,
                    });
                }
                InputEvent::MouseMove { x, y } => legacy.push(WindowEvent::PointerMove {
                    x: x.round() as i32,
                    y: y.round() as i32,
                    left_button: self.left_button_down,
                }),
                InputEvent::MouseUp {
                    button: MouseButton::Left,
                    x,
                    y,
                    ..
                } => {
                    self.left_button_down = false;
                    legacy.push(WindowEvent::PointerUp {
                        x: x.round() as i32,
                        y: y.round() as i32,
                    });
                }
                _ => {}
            }
        }
        legacy
    }
}
