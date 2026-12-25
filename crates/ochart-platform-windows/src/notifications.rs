//! Desktop notifications.
//!
//! [`show_notification`] prefers a shell notification balloon attached to a message-only window
//! (`Shell_NotifyIconW` with `NIF_INFO`), which works for unpackaged Win32 applications on
//! Windows 10/11 where the shell renders it as a toast-style notification. If the shell rejects
//! the balloon, a native WinRT toast (`ToastNotificationManager`) is attempted with the app id
//! `OChart.OChart` (functional once the installer registers a Start-menu shortcut with that
//! AUMID); as a last resort a modal message box is shown. The background balloon lives for a few
//! seconds on a helper thread so the caller is never blocked.

use std::mem::size_of;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ochart_platform::{PlatformError, PlatformErrorKind};
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, NOTIFYICONDATAW_0, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HWND_MESSAGE,
    IDI_INFORMATION, LoadIconW, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MSG,
    MessageBoxW, PM_REMOVE, PeekMessageW, RegisterClassExW, TranslateMessage, UnregisterClassW,
    WNDCLASSEXW, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, w};

/// Application user model id used for the WinRT toast path.
const TOAST_APP_ID: &str = "OChart.OChart";
/// Window class of the helper message-only window used for shell balloons.
const BALLOON_CLASS: PCWSTR = w!("OChartNotificationBalloon");
/// How long the balloon helper keeps the tray icon alive.
const BALLOON_VISIBLE_MS: u64 = 6000;

/// Escapes text for inclusion in toast XML.
fn escape_xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            // XML 1.0 forbids most control characters; replace them with spaces.
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => escaped.push(' '),
            c => escaped.push(c),
        }
    }
    escaped
}

/// Copies `text` into a fixed UTF-16 buffer as a null-terminated string.
fn copy_utf16(text: &str, buffer: &mut [u16]) {
    if buffer.is_empty() {
        return;
    }
    let limit = buffer.len() - 1;
    let mut written = 0;
    for unit in text.encode_utf16() {
        if written >= limit {
            break;
        }
        buffer[written] = unit;
        written += 1;
    }
    buffer[written] = 0;
}

struct WinRtGuard {
    uninitialize: bool,
}

impl WinRtGuard {
    fn new() -> Result<Self, PlatformError> {
        // SAFETY: RoInitialize initialises the Windows Runtime for this thread. S_OK and S_FALSE
        // both need one RoUninitialize; RPC_E_CHANGED_MODE means the host already initialised the
        // thread in another mode and we must not uninitialise it.
        match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            Ok(()) => Ok(Self { uninitialize: true }),
            Err(error) if error.code().0 == 0x8001_0106u32 as i32 => Ok(Self {
                uninitialize: false,
            }),
            Err(error) => Err(PlatformError::windows(&error)),
        }
    }
}

impl Drop for WinRtGuard {
    fn drop(&mut self) {
        if self.uninitialize {
            // SAFETY: paired with the successful RoInitialize in WinRtGuard::new on this thread.
            unsafe { RoUninitialize() };
        }
    }
}

/// Attempts to deliver a native WinRT toast under the `OChart.OChart` app id.
fn try_toast(title: &str, body: &str) -> Result<(), PlatformError> {
    let _runtime = WinRtGuard::new()?;
    let xml = format!(
        "<toast><visual><binding template=\"ToastText02\"><text id=\"1\">{}</text><text id=\"2\">{}</text></binding></visual></toast>",
        escape_xml(title),
        escape_xml(body)
    );
    let document = XmlDocument::new().map_err(|error| PlatformError::windows(&error))?;
    document
        .LoadXml(&HSTRING::from(xml))
        .map_err(|error| PlatformError::windows(&error))?;
    let notification = ToastNotification::CreateToastNotification(&document)
        .map_err(|error| PlatformError::windows(&error))?;
    let notifier =
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(TOAST_APP_ID))
            .map_err(|error| PlatformError::windows(&error))?;
    notifier
        .Show(&notification)
        .map_err(|error| PlatformError::windows(&error))?;
    Ok(())
}

unsafe extern "system" fn balloon_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: default handling for a message-only window that owns no custom state.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

struct BalloonWindow {
    hwnd: HWND,
    instance: HINSTANCE,
    icon: windows::Win32::UI::WindowsAndMessaging::HICON,
}

impl BalloonWindow {
    fn create() -> Result<Self, String> {
        // SAFETY: GetModuleHandleW(None) returns this executable's module handle.
        let module = unsafe { GetModuleHandleW(None) }.map_err(|error| error.to_string())?;
        let instance = HINSTANCE(module.0);
        let class = WNDCLASSEXW {
            cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).map_err(|_| "class size".to_owned())?,
            style: Default::default(),
            lpfnWndProc: Some(balloon_window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: Default::default(),
            hCursor: Default::default(),
            hbrBackground: Default::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: BALLOON_CLASS,
            hIconSm: Default::default(),
        };
        // SAFETY: `class` is fully initialised with a static class name that lives forever.
        if unsafe { RegisterClassExW(&class) } == 0 {
            // SAFETY: GetLastError reads the calling thread's last error.
            let last_error = unsafe { GetLastError() };
            if last_error != ERROR_CLASS_ALREADY_EXISTS {
                return Err(format!("RegisterClassExW failed: {last_error:?}"));
            }
        }
        // SAFETY: class name is registered; HWND_MESSAGE creates a message-only window that
        // receives shell callbacks without appearing on screen.
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                BALLOON_CLASS,
                w!("OChart"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )
        }
        .map_err(|error| format!("CreateWindowExW failed: {error}"))?;
        // SAFETY: loads the shared system information icon; no allocation to release.
        let icon = unsafe { LoadIconW(None, IDI_INFORMATION) }.unwrap_or_default();
        Ok(Self {
            hwnd,
            instance,
            icon,
        })
    }
}

impl Drop for BalloonWindow {
    fn drop(&mut self) {
        // SAFETY: hwnd was created by this struct and is destroyed exactly once.
        let _ = unsafe { DestroyWindow(self.hwnd) };
        // SAFETY: class name is static and the instance is the one used to register it.
        let _ = unsafe { UnregisterClassW(BALLOON_CLASS, Some(self.instance)) };
    }
}

fn shell_icon_data(
    window: &BalloonWindow,
    flags: windows::Win32::UI::Shell::NOTIFY_ICON_DATA_FLAGS,
) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window.hwnd,
        uID: 1,
        uFlags: flags,
        hIcon: window.icon,
        Anonymous: NOTIFYICONDATAW_0 { uTimeout: 5000 },
        dwInfoFlags: NIIF_INFO | NIIF_RESPECT_QUIET_TIME,
        ..Default::default()
    };
    copy_utf16("OChart", &mut data.szTip);
    data
}

fn pump_thread_messages() {
    let mut message = MSG::default();
    loop {
        // SAFETY: message is a valid out pointer for PeekMessageW; PM_REMOVE removes the message
        // and a null hwnd filter receives all thread messages.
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
}

fn show_balloon_here(title: &str, body: &str) -> Result<BalloonWindow, String> {
    let window = BalloonWindow::create()?;
    let add_data = shell_icon_data(&window, NIF_MESSAGE | NIF_ICON | NIF_TIP);
    // SAFETY: add_data is a fully initialised NOTIFYICONDATAW whose window is alive.
    if !unsafe { Shell_NotifyIconW(NIM_ADD, &add_data) }.as_bool() {
        return Err("Shell_NotifyIconW(NIM_ADD) failed".to_owned());
    }
    let mut info_data = shell_icon_data(&window, NIF_INFO);
    copy_utf16(title, &mut info_data.szInfoTitle);
    copy_utf16(body, &mut info_data.szInfo);
    // SAFETY: info_data references the icon added above and contains null-terminated strings.
    let modified = unsafe { Shell_NotifyIconW(NIM_MODIFY, &info_data) }.as_bool();
    if !modified {
        // SAFETY: removes the icon added above.
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &add_data) };
        return Err("Shell_NotifyIconW(NIM_MODIFY) failed".to_owned());
    }
    Ok(window)
}

fn remove_balloon(window: &BalloonWindow) {
    let data = shell_icon_data(window, Default::default());
    // SAFETY: removes the icon previously added for this window.
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
}

/// Shows a shell notification balloon on a detached helper thread.
fn try_balloon(title: &str, body: &str) -> Result<(), PlatformError> {
    let title = title.to_owned();
    let body = body.to_owned();
    let (sender, receiver) = mpsc::channel::<Result<(), String>>();
    std::thread::Builder::new()
        .name("ochart-notify".to_owned())
        .spawn(move || match show_balloon_here(&title, &body) {
            Ok(window) => {
                let _ = sender.send(Ok(()));
                let deadline = Instant::now() + Duration::from_millis(BALLOON_VISIBLE_MS);
                while Instant::now() < deadline {
                    pump_thread_messages();
                    std::thread::sleep(Duration::from_millis(25));
                }
                remove_balloon(&window);
                drop(window);
            }
            Err(message) => {
                let _ = sender.send(Err(message));
            }
        })
        .map_err(|error| {
            PlatformError::new(
                PlatformErrorKind::Other,
                format!("failed to start notification thread: {error}"),
            )
        })?;
    match receiver.recv_timeout(Duration::from_secs(3)) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(message)) => Err(PlatformError::new(PlatformErrorKind::Windows, message)),
        Err(_) => Err(PlatformError::new(
            PlatformErrorKind::Other,
            "notification thread did not report a result in time",
        )),
    }
}

/// Shows an informational message box on a detached thread when no non-blocking notification
/// path worked, so the caller is never blocked by the fallback.
fn spawn_fallback_message(title: &str, body: &str) -> Result<(), PlatformError> {
    let title_wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let body_wide: Vec<u16> = body.encode_utf16().chain(std::iter::once(0)).collect();
    std::thread::Builder::new()
        .name("ochart-notify-fallback".to_owned())
        .spawn(move || {
            // SAFETY: both strings are null-terminated and owned by this thread for the call.
            let _ = unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(body_wide.as_ptr()),
                    PCWSTR(title_wide.as_ptr()),
                    MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST,
                )
            };
        })
        .map(|_| ())
        .map_err(|error| {
            PlatformError::new(
                PlatformErrorKind::Other,
                format!("failed to start message box thread: {error}"),
            )
        })
}

/// Shows a desktop notification with `title` and `body`.
///
/// Delivery order:
/// 1. a shell notification balloon (`Shell_NotifyIconW` with `NIF_INFO`), which works for
///    unpackaged Win32 apps and is shown for a few seconds by a helper thread;
/// 2. if the shell rejects the balloon, a WinRT toast under the `OChart.OChart` app id (active
///    once the installer registers a matching Start-menu shortcut);
/// 3. as a last resort, an informational message box on a detached thread.
///
/// The call returns as soon as one path accepts the notification and never blocks on a modal
/// dialog.
///
/// # Errors
///
/// Returns [`PlatformError`] only when every delivery path, including starting the fallback
/// thread, fails.
pub fn show_notification(title: &str, body: &str) -> Result<(), PlatformError> {
    let balloon_error = match try_balloon(title, body) {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    let toast_error = match try_toast(title, body) {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    spawn_fallback_message(title, body).map_err(|message_error| {
        PlatformError::new(
            PlatformErrorKind::Windows,
            format!(
                "notification failed: balloon ({balloon_error}); toast ({toast_error}); message box ({message_error})"
            ),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_xml_handles_markup_and_control_characters() {
        assert_eq!(
            escape_xml("A <b> & \"c\" 'd'"),
            "A &lt;b&gt; &amp; &quot;c&quot; &apos;d&apos;"
        );
        assert_eq!(escape_xml("line1\nline2\u{0007}"), "line1\nline2 ");
        assert_eq!(escape_xml("plain"), "plain");
    }

    #[test]
    fn copy_utf16_truncates_and_terminates() {
        let mut buffer = [0xABCDu16; 5];
        copy_utf16("abcdefgh", &mut buffer);
        assert_eq!(
            buffer,
            [b'a' as u16, b'b' as u16, b'c' as u16, b'd' as u16, 0]
        );
        let mut tiny = [9u16; 1];
        copy_utf16("abc", &mut tiny);
        assert_eq!(tiny, [0]);
    }
}
