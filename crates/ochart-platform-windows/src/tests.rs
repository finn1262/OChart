//! Tests for the Win32 platform backend: window pump, clipboard, DPAPI, WIC codec, clock, paths.

use std::ffi::c_void;
use std::time::{SystemTime, UNIX_EPOCH};

use ochart_platform::event::{InputEvent, Key, Modifiers, MouseButton};
use ochart_platform::{
    Clipboard, Clock, Cursor, ImageCodec, ImageData, PlatformWindow, WindowOptions,
};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_VSC, MapVirtualKeyW};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, WM_CHAR, WM_CLOSE, WM_DPICHANGED, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETFOCUS,
};

use crate::{
    NativeWindow, SystemClock, WicCodec, WindowEvent, WindowsClipboard, WindowsWindow,
    app_data_dir, ensure_app_data_dir, protect_secret, unprotect_secret,
};

/// Serializes tests that create real top-level windows. Showing a window activates it and sends
/// focus messages to other windows in the process, which would corrupt event-sequence assertions
/// in tests running concurrently on other threads.
pub(crate) fn window_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `WM_MOUSELEAVE` (0x02A3), sent directly in tests to exercise the MouseLeave translation.
const WM_MOUSELEAVE: u32 = 0x02A3;

fn lparam_xy(x: i32, y: i32) -> isize {
    ((((y as u16) as u32) << 16) | ((x as u16) as u32)) as isize
}

fn send(hwnd: HWND, message: u32, wparam: usize, lparam: isize) {
    // SAFETY: test helper sends messages to a live window created by this test; any raw pointer
    // passed as lparam is valid for the synchronous duration of SendMessageW.
    let _ = unsafe { SendMessageW(hwnd, message, Some(WPARAM(wparam)), Some(LPARAM(lparam))) };
}

fn wheel_wparam(raw_delta: i16) -> usize {
    ((raw_delta as u16) as usize) << 16
}

fn screen_lparam(hwnd: HWND, x: i32, y: i32) -> isize {
    let mut point = POINT { x, y };
    // SAFETY: hwnd is live and point is a valid in/out POINT.
    let _ = unsafe { ClientToScreen(hwnd, &mut point) };
    lparam_xy(point.x, point.y)
}

#[test]
fn system_clock_tracks_wall_time() {
    let clock = SystemClock::new();
    let expected = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after the epoch")
        .as_millis() as i64;
    let before = clock.now_ms();
    let after = clock.now_ms();
    assert!(before <= after, "clock must not go backwards");
    assert!(
        (before - expected).abs() < 5_000,
        "clock {before} vs {expected}"
    );
    assert!(
        before > 1_700_000_000_000,
        "clock must report epoch milliseconds"
    );
}

#[test]
fn app_data_dir_points_to_local_app_data() {
    let directory = app_data_dir().expect("LOCALAPPDATA is available");
    assert!(directory.is_absolute());
    assert_eq!(
        directory.file_name().and_then(|name| name.to_str()),
        Some("OChart")
    );
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|value| !value.is_empty()) {
        assert_eq!(directory, std::path::PathBuf::from(local).join("OChart"));
    }
    let ensured = ensure_app_data_dir().expect("app data directory is created");
    assert_eq!(ensured, directory);
    assert!(ensured.is_dir());
}

#[test]
fn clipboard_round_trips_unicode_text() {
    let mut clipboard = WindowsClipboard::new();
    let previous = clipboard.get_text();
    let samples = [
        "OChart clipboard 123",
        "line one\nline two\ttabbed",
        "Unicode: \u{00e9}\u{2713}\u{1f600}",
        "",
    ];
    for sample in samples {
        clipboard.set_text(sample);
        assert_eq!(
            clipboard.get_text().as_deref(),
            Some(sample),
            "sample {sample:?}"
        );
    }
    assert!(clipboard.try_set_text("trailing space "));
    assert_eq!(clipboard.get_text().as_deref(), Some("trailing space "));
    if let Some(previous) = previous {
        let _ = clipboard.try_set_text(&previous);
    }
}

#[test]
fn dpapi_round_trips_and_rejects_tampering() {
    let plaintext = b"webhook-secret-\x00\x01\xff-OChart";
    let ciphertext = protect_secret(plaintext).expect("DPAPI protects secrets");
    assert_ne!(ciphertext, plaintext);
    assert!(ciphertext.len() > plaintext.len());
    let recovered = unprotect_secret(&ciphertext).expect("DPAPI unprotects secrets");
    assert_eq!(recovered, plaintext);

    let second = protect_secret(plaintext).expect("second protection");
    assert_ne!(ciphertext, second, "DPAPI uses fresh randomness per call");
    assert_eq!(
        unprotect_secret(&second).expect("second unprotect"),
        plaintext
    );

    assert!(protect_secret(b"").is_err(), "empty plaintext is rejected");

    let mut tampered = ciphertext.clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 0x5A;
    assert!(
        unprotect_secret(&tampered).is_err(),
        "tampered ciphertext must fail"
    );
    assert!(unprotect_secret(b"not dpapi data").is_err());
    assert!(unprotect_secret(b"").is_err());
}

fn sample_image() -> ImageData {
    let pixels: [[u8; 4]; 6] = [
        [255, 0, 0, 255],
        [0, 255, 0, 128],
        [0, 0, 255, 0],
        [255, 255, 255, 255],
        [0, 0, 0, 255],
        [128, 64, 32, 200],
    ];
    let mut rgba = Vec::new();
    for pixel in pixels {
        rgba.extend_from_slice(&pixel);
    }
    ImageData::new(3, 2, rgba).expect("3x2 image")
}

#[test]
fn wic_png_round_trips_rgba_images() {
    let mut codec = WicCodec::new();
    let image = sample_image();
    let png = codec.encode_png(&image).expect("PNG encodes");
    assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    assert_eq!(
        codec.encode_png(&image).expect("second PNG"),
        png,
        "encoding is deterministic"
    );

    let decoded = codec.decode_png(&png).expect("PNG decodes");
    assert_eq!(decoded.width, 3);
    assert_eq!(decoded.height, 2);
    assert_eq!(decoded.rgba.len(), 3 * 2 * 4);
    // Alpha is preserved bit-exactly; RGB is preserved for visible pixels (a fully transparent
    // pixel may have its colour channels cleared by the encoder).
    for (index, (original, round_trip)) in image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(decoded.rgba.as_chunks::<4>().0.iter())
        .enumerate()
    {
        assert_eq!(round_trip[3], original[3], "pixel {index} alpha");
        if original[3] > 0 {
            assert_eq!(round_trip, original, "pixel {index} colour");
        }
    }

    // A larger gradient round-trips exactly and decodes to the same size.
    let (width, height) = (64u32, 32u32);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            rgba.extend_from_slice(&[(x * 4) as u8, (y * 8) as u8, ((x + y) * 3) as u8, 255]);
        }
    }
    let gradient = ImageData::new(width, height, rgba).expect("gradient image");
    let encoded = codec.encode_png(&gradient).expect("gradient PNG");
    let decoded = codec.decode_png(&encoded).expect("gradient decodes");
    assert_eq!(decoded, gradient);
}

#[test]
fn wic_rejects_invalid_images_and_bytes() {
    let mut codec = WicCodec::new();
    let invalid = [
        ImageData {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        },
        ImageData {
            width: 2,
            height: 2,
            rgba: vec![0; 15],
        },
        ImageData {
            width: 20_000,
            height: 1,
            rgba: vec![0; 20_000 * 4],
        },
        ImageData {
            width: 16_384,
            height: 16_384,
            rgba: vec![0; 16],
        },
    ];
    for image in invalid {
        assert!(codec.encode_png(&image).is_err());
    }
    assert!(codec.decode_png(&[]).is_err());
    assert!(codec.decode_png(b"definitely not an image").is_err());
    let png = codec.encode_png(&sample_image()).expect("valid PNG");
    assert!(
        codec.decode_png(&png[..png.len() / 2]).is_err(),
        "truncated PNG must fail"
    );
}

#[test]
fn wic_bmp_round_trips_opaque_images() {
    let mut codec = WicCodec::new();
    let image = ImageData::new(
        3,
        2,
        vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255, 10, 20, 30, 255, 40,
            50, 60, 255,
        ],
    )
    .expect("opaque image");
    let bmp = codec.encode_bmp(&image).expect("BMP encodes");
    assert_eq!(&bmp[..2], b"BM");
    let decoded = codec.decode_bmp(&bmp).expect("BMP decodes");
    assert_eq!(decoded, image);
    assert!(codec.decode_bmp(b"BM not really").is_err());
}

#[test]
fn wic_enforces_pixel_limit_before_allocating() {
    let mut codec = WicCodec::new();
    // 16,384 x 4,096 = 67,108,864 pixels exceeds the 33,554,432 pixel ceiling: rejected by the
    // dimension check before any buffer is allocated.
    let over = ImageData {
        width: 16_384,
        height: 4_096,
        rgba: vec![0; 16],
    };
    let error = codec.encode_png(&over).expect_err("over pixel cap");
    assert!(
        error.message().contains("pixel limit"),
        "unexpected error: {error}"
    );
    // 16,384 x 2,048 equals the ceiling, so it passes the dimension check and fails on the
    // mismatched RGBA buffer length instead.
    let at_cap = ImageData {
        width: 16_384,
        height: 2_048,
        rgba: vec![0; 16],
    };
    let error = codec
        .encode_png(&at_cap)
        .expect_err("buffer length mismatch");
    assert!(
        error.message().contains("image buffer"),
        "unexpected error: {error}"
    );
}

#[test]
fn windows_window_pumps_translated_input_events() {
    let _window_guard = window_test_lock();
    let options = WindowOptions::popup("OChart pump test", 320, 200).with_min_size(200, 120);
    let mut window = WindowsWindow::create(&options).expect("window is created");
    let hwnd = HWND(window.raw_handle() as *mut c_void);
    assert_ne!(window.raw_handle(), 0);
    let _ = window.pump_events();
    assert_eq!(window.client_size(), (320, 200));
    let dpi = window.dpi_scale();
    assert!((1.0..=4.0).contains(&dpi), "unexpected dpi scale {dpi}");

    // Printable characters merge; control characters are suppressed; surrogate pairs combine.
    send(hwnd, WM_CHAR, 'a' as usize, 0);
    send(hwnd, WM_CHAR, 'b' as usize, 0);
    send(hwnd, WM_CHAR, 0x0D, 0);
    send(hwnd, WM_CHAR, 0x08, 0);
    send(hwnd, WM_CHAR, 0x09, 0);
    send(hwnd, WM_CHAR, 0x1B, 0);
    send(hwnd, WM_CHAR, 0x7F, 0);
    send(hwnd, WM_CHAR, 0xD83D, 0);
    send(hwnd, WM_CHAR, 0xDE00, 0);

    // Keys: named keys, printable keys lowercased, auto-repeat and key-up. Modifier keys emit
    // ModifiersChanged (press, auto-repeat suppressed, release) instead of KeyDown/KeyUp.
    // The printable expectation is derived from the active layout so the test also passes on
    // non-QWERTY layouts (VK 0x41 is 'a' on QWERTY but 'q' on AZERTY).
    // SAFETY: MapVirtualKeyW maps a virtual-key code to a scan code and takes no pointers.
    let letter_scan = unsafe { MapVirtualKeyW(0x41, MAPVK_VK_TO_VSC) };
    let expected_letter = crate::input::key_for_vk(0x41, letter_scan)
        .expect("VK_A resolves to a printable key on the active layout");
    assert!(matches!(expected_letter, Key::Char(character) if !character.is_control()));
    let letter_lparam = 1 | ((letter_scan as isize) << 16);
    send(hwnd, WM_KEYDOWN, 0x1B, 1);
    send(hwnd, WM_KEYDOWN, 0x41, letter_lparam);
    send(hwnd, WM_KEYDOWN, 0x41, letter_lparam | (1 << 30));
    send(hwnd, WM_KEYUP, 0x41, letter_lparam | (3 << 30));
    send(hwnd, WM_KEYDOWN, 0x70, 1);
    // VK_CONTROL down, auto-repeat (suppressed), up; VK_SHIFT and VK_MENU down/up.
    send(hwnd, WM_KEYDOWN, 0x11, 1);
    send(hwnd, WM_KEYDOWN, 0x11, 1 | (1 << 30));
    send(hwnd, WM_KEYUP, 0x11, 1 | (3 << 30));
    send(hwnd, WM_KEYDOWN, 0x10, 1);
    send(hwnd, WM_KEYUP, 0x10, 1 | (3 << 30));
    send(hwnd, WM_KEYDOWN, 0x12, 1);
    send(hwnd, WM_KEYUP, 0x12, 1 | (3 << 30));

    // Focus, pointer motion and all three mouse buttons.
    send(hwnd, WM_SETFOCUS, 0, 0);
    send(hwnd, WM_KILLFOCUS, 0, 0);
    send(hwnd, WM_MOUSEMOVE, 0, lparam_xy(11, 22));
    send(hwnd, WM_LBUTTONDOWN, 0x0001, lparam_xy(10, 20));
    send(hwnd, WM_MOUSEMOVE, 0x0001, lparam_xy(15, 25));
    send(hwnd, WM_LBUTTONUP, 0, lparam_xy(16, 26));
    send(hwnd, WM_RBUTTONDOWN, 0x0002, lparam_xy(30, 40));
    send(hwnd, WM_RBUTTONUP, 0, lparam_xy(30, 40));
    send(hwnd, WM_MBUTTONDOWN, 0x0010, lparam_xy(50, 60));
    send(hwnd, WM_MBUTTONUP, 0, lparam_xy(50, 60));

    // Wheel: screen coordinates are converted to client pixels, raw 120 -> 60 logical pixels.
    let wheel_position = screen_lparam(hwnd, 50, 60);
    send(hwnd, WM_MOUSEWHEEL, wheel_wparam(120), wheel_position);
    send(hwnd, WM_MOUSEWHEEL, wheel_wparam(-120), wheel_position);
    send(hwnd, WM_MOUSEHWHEEL, wheel_wparam(120), wheel_position);

    // The synthetic WM_MOUSEMOVE above arms TrackMouseEvent(TME_LEAVE); when the real cursor
    // is outside the test window Windows may append one asynchronous MouseLeave while pumping.
    // A dedicated test below covers WM_MOUSELEAVE deterministically, so ignore MouseLeave here.
    let events: Vec<InputEvent> = window
        .pump_events()
        .into_iter()
        .filter(|event| !matches!(event, InputEvent::MouseLeave))
        .collect();
    assert_eq!(events.len(), 26, "events: {events:?}");

    assert_eq!(events[0], InputEvent::TextInput("ab\u{1F600}".to_owned()));
    assert!(matches!(
        events[1],
        InputEvent::KeyDown {
            key: Key::Escape,
            repeat: false,
            ..
        }
    ));
    assert!(matches!(
        events[2],
        InputEvent::KeyDown {
            key,
            repeat: false,
            ..
        } if key == expected_letter
    ));
    assert!(matches!(
        events[3],
        InputEvent::KeyDown {
            key,
            repeat: true,
            ..
        } if key == expected_letter
    ));
    assert!(matches!(
        events[4],
        InputEvent::KeyUp { key, .. } if key == expected_letter
    ));
    assert!(matches!(
        events[5],
        InputEvent::KeyDown {
            key: Key::F1,
            repeat: false,
            ..
        }
    ));
    // Modifier keys: Ctrl down/up (repeat suppressed), Shift down/up, Alt down/up.
    assert!(matches!(
        events[6],
        InputEvent::ModifiersChanged(modifiers) if modifiers.ctrl
    ));
    assert!(matches!(
        events[7],
        InputEvent::ModifiersChanged(modifiers) if !modifiers.ctrl
    ));
    assert!(matches!(
        events[8],
        InputEvent::ModifiersChanged(modifiers) if modifiers.shift
    ));
    assert!(matches!(
        events[9],
        InputEvent::ModifiersChanged(modifiers) if !modifiers.shift
    ));
    assert!(matches!(
        events[10],
        InputEvent::ModifiersChanged(modifiers) if modifiers.alt
    ));
    assert!(matches!(
        events[11],
        InputEvent::ModifiersChanged(modifiers) if !modifiers.alt
    ));
    assert_eq!(events[12], InputEvent::Focused(true));
    assert_eq!(events[13], InputEvent::Focused(false));
    assert_eq!(events[14], InputEvent::ModifiersChanged(Modifiers::NONE));
    assert_eq!(events[15], InputEvent::MouseMove { x: 11.0, y: 22.0 });
    assert!(matches!(
        events[16],
        InputEvent::MouseDown {
            button: MouseButton::Left,
            x: 10.0,
            y: 20.0,
            ..
        }
    ));
    assert_eq!(events[17], InputEvent::MouseMove { x: 15.0, y: 25.0 });
    assert!(matches!(
        events[18],
        InputEvent::MouseUp {
            button: MouseButton::Left,
            x: 16.0,
            y: 26.0,
            ..
        }
    ));
    assert!(matches!(
        events[19],
        InputEvent::MouseDown {
            button: MouseButton::Right,
            x: 30.0,
            y: 40.0,
            ..
        }
    ));
    assert!(matches!(
        events[20],
        InputEvent::MouseUp {
            button: MouseButton::Right,
            ..
        }
    ));
    assert!(matches!(
        events[21],
        InputEvent::MouseDown {
            button: MouseButton::Middle,
            x: 50.0,
            y: 60.0,
            ..
        }
    ));
    assert!(matches!(
        events[22],
        InputEvent::MouseUp {
            button: MouseButton::Middle,
            ..
        }
    ));

    let wheel = |event: &InputEvent| match *event {
        InputEvent::Wheel {
            x,
            y,
            delta_x,
            delta_y,
            ..
        } => {
            assert!((x - 50.0).abs() <= 1.0, "wheel x {x}");
            assert!((y - 60.0).abs() <= 1.0, "wheel y {y}");
            (delta_x, delta_y)
        }
        ref other => panic!("expected wheel event, got {other:?}"),
    };
    assert_eq!(wheel(&events[23]), (0.0, 60.0));
    assert_eq!(wheel(&events[24]), (0.0, -60.0));
    assert_eq!(wheel(&events[25]), (60.0, 0.0));

    // DPI change: event carries the new scale and the window applies the suggested rectangle.
    let suggested = RECT {
        left: 100,
        top: 100,
        right: 580,
        bottom: 400,
    };
    send(
        hwnd,
        WM_DPICHANGED,
        (144usize << 16) | 144,
        (&suggested as *const RECT) as isize,
    );
    let events = window.pump_events();
    assert!(
        events.iter().any(
            |event| matches!(event, InputEvent::DpiChanged { scale } if (*scale - 1.5).abs() < 1e-6)
        ),
        "events: {events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            InputEvent::Resize {
                width: 480,
                height: 300
            }
        )),
        "events after WM_DPICHANGED: {events:?}"
    );
    assert_eq!(window.client_size(), (480, 300));

    // These calls must not panic and produce no events.
    window.set_title("OChart renamed");
    window.set_cursor(Cursor::IBeam);
    window.request_redraw();
    let _ = window.pump_events();

    send(hwnd, WM_CLOSE, 0, 0);
    let close_events = window.pump_events();
    assert!(
        close_events.contains(&InputEvent::CloseRequested),
        "events: {close_events:?}"
    );
    assert!(
        close_events
            .iter()
            .all(|event| matches!(event, InputEvent::CloseRequested | InputEvent::MouseLeave)),
        "unexpected events on close: {close_events:?}"
    );

    // The trait object surface behaves identically.
    let mut boxed: Box<dyn PlatformWindow> = Box::new(window);
    boxed.set_cursor(Cursor::Hand);
    boxed.set_title("OChart boxed");
    boxed.request_redraw();
    assert_eq!(boxed.client_size(), (480, 300));
    assert_eq!(boxed.raw_handle(), hwnd.0 as isize);
    let _ = boxed.pump_events();
}

#[test]
fn windows_window_emits_mouse_leave() {
    let _window_guard = window_test_lock();
    let options = WindowOptions::popup("OChart mouse leave test", 320, 200);
    let mut window = WindowsWindow::create(&options).expect("window is created");
    let hwnd = HWND(window.raw_handle() as *mut c_void);
    // Drain creation messages without sending WM_MOUSEMOVE, so TrackMouseEvent is not armed.
    let _ = window.pump_events();
    send(hwnd, WM_MOUSELEAVE, 0, 0);
    assert_eq!(window.pump_events(), vec![InputEvent::MouseLeave]);
    // A re-entered pointer arms tracking again on the next WM_MOUSEMOVE; a second leave still
    // translates through the same handler.
    send(hwnd, WM_MOUSELEAVE, 0, 0);
    assert_eq!(window.pump_events(), vec![InputEvent::MouseLeave]);
}

#[test]
fn native_window_keeps_spike_a_vocabulary() {
    let _window_guard = window_test_lock();
    let options = WindowOptions::overlapped("OChart legacy", 400, 300);
    let mut window = NativeWindow::create(&options).expect("overlapped window is created");
    let hwnd = HWND(window.raw_handle() as *mut c_void);
    let _ = window.pump_events();
    assert_eq!(window.client_size(), (400, 300));
    assert!(window.dpi_scale() >= 1.0);

    let wheel_position = screen_lparam(hwnd, 40, 50);
    send(hwnd, WM_MOUSEWHEEL, wheel_wparam(120), wheel_position);
    send(hwnd, WM_LBUTTONDOWN, 0x0001, lparam_xy(12, 34));
    send(hwnd, WM_MOUSEMOVE, 0x0001, lparam_xy(18, 38));
    send(hwnd, WM_LBUTTONUP, 0, lparam_xy(20, 40));
    send(hwnd, WM_MOUSEMOVE, 0, lparam_xy(21, 41));
    send(hwnd, WM_KEYDOWN, 0x1B, 1);

    assert_eq!(
        window.pump_events(),
        vec![
            WindowEvent::Wheel {
                delta: 120,
                x: 40,
                y: 50
            },
            WindowEvent::PointerDown { x: 12, y: 34 },
            WindowEvent::PointerMove {
                x: 18,
                y: 38,
                left_button: true
            },
            WindowEvent::PointerUp { x: 20, y: 40 },
            WindowEvent::PointerMove {
                x: 21,
                y: 41,
                left_button: false
            },
            WindowEvent::KeyDown { key: 0x1B },
        ]
    );

    send(hwnd, WM_CLOSE, 0, 0);
    assert_eq!(window.pump_events(), vec![WindowEvent::CloseRequested]);
}

#[test]
fn console_attach_is_idempotent_and_preserves_valid_std_handles() {
    use windows::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows::Win32::System::Console::{GetStdHandle, STD_OUTPUT_HANDLE};

    // A test harness captures stdout through a pipe/file handle, which is valid. Attaching the
    // parent console must never replace an already valid (redirected) standard handle.
    // SAFETY: GetStdHandle takes a constant selector and no pointers; it only queries this
    // process's standard handle and does not transfer ownership.
    let before = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }
        .ok()
        .filter(|handle| crate::console::handle_is_valid(*handle));
    let _ = crate::attach_parent_console();
    let _ = crate::attach_parent_console();
    // SAFETY: GetStdHandle takes a constant selector and no pointers; it only queries this
    // process's standard handle and does not transfer ownership.
    let after = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }.ok();
    if let Some(before) = before {
        assert_eq!(
            after,
            Some(before),
            "a valid/redirected stdout handle must be preserved"
        );
    }
    assert!(!crate::console::handle_is_valid(HANDLE(
        std::ptr::null_mut()
    )));
    assert!(!crate::console::handle_is_valid(INVALID_HANDLE_VALUE));
    assert!(crate::console::handle_is_valid(HANDLE(
        0x1234usize as *mut _
    )));
}

#[test]
fn process_memory_counters_report_current_working_set() {
    let memory = crate::process_memory_counters().expect("K32GetProcessMemoryInfo succeeds");
    assert!(memory.working_set_bytes > 0);
    assert!(memory.peak_working_set_bytes >= memory.working_set_bytes);
    assert!(memory.pagefile_bytes > 0);
    assert!(memory.peak_pagefile_bytes >= memory.pagefile_bytes);
    assert!(crate::process_working_set_bytes().is_some_and(|bytes| bytes > 0));
}

#[test]
#[ignore = "shows a desktop notification; run with --ignored --nocapture"]
fn show_notification_delivers_without_blocking() {
    let started = std::time::Instant::now();
    crate::show_notification("OChart", "Platform notification check")
        .expect("notification path is accepted");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "show_notification must not block on a modal dialog"
    );
    std::thread::sleep(std::time::Duration::from_millis(500));
}
