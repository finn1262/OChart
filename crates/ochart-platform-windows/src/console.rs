//! Console attachment for the Windows GUI-subsystem release executable.
//!
//! The release binary is linked with the Windows GUI subsystem so launching OChart without
//! arguments never flashes a console window. Command-line modes (version/help, `--smoke`,
//! `fetch`, `spike-a`, `--bench-app`) call [`attach_parent_console`] before producing output so
//! they still work from PowerShell, cmd and redirected pipes.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetConsoleWindow, GetStdHandle, STD_ERROR_HANDLE,
    STD_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
};
use windows::core::PCWSTR;

/// Encodes `text` as a NUL-terminated UTF-16 string for Win32 wide APIs.
fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// True when `handle` is a usable standard handle (neither null nor `INVALID_HANDLE_VALUE`).
pub(crate) fn handle_is_valid(handle: HANDLE) -> bool {
    !handle.0.is_null() && handle != INVALID_HANDLE_VALUE
}

/// Reads the current process standard handle for `which`, when valid.
fn configured_handle(which: STD_HANDLE) -> Option<HANDLE> {
    // SAFETY: GetStdHandle takes a constant selector and no pointers.
    match unsafe { GetStdHandle(which) } {
        Ok(handle) if handle_is_valid(handle) => Some(handle),
        _ => None,
    }
}

/// Opens `CONOUT$` or `CONIN$` for the attached console, sharing it with the parent shell.
fn open_console_device(name: &str, access: u32) -> Option<HANDLE> {
    let path = wide(name);
    // SAFETY: `path` is a NUL-terminated wide string that outlives the call; the console device
    // exists while this process is attached to a console; read/write sharing keeps the parent
    // shell usable; no security attributes or template handle are needed.
    unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .ok()
    .filter(|handle| handle_is_valid(*handle))
}

/// Attaches the process to its parent console and repairs missing standard handles.
///
/// A release build is a Windows GUI-subsystem executable (`subsystem = 2`), so double-clicking
/// the app or launching it without arguments never opens a console window. When the binary is
/// started from PowerShell/cmd with command-line arguments, this helper:
///
/// 1. Calls `AttachConsole(ATTACH_PARENT_PROCESS)` so output can reach the parent console.
/// 2. Leaves already valid standard handles untouched - redirected pipes and files (for example
///    `ochart.exe --smoke | Out-File log.txt`, `--screenshot` runs and test harnesses capturing
///    stdout) keep working unchanged.
/// 3. Opens `CONOUT$` / `CONIN$` and installs them with `SetStdHandle` for whichever standard
///    handles were absent or invalid, so Rust `println!` / `eprintln!` and stdin work against
///    the attached console.
///
/// It is safe to call from console-subsystem debug builds and tests: when the process already
/// has a console, `AttachConsole` fails harmlessly and valid handles are never replaced.
///
/// Returns `true` when the process is attached to a console after the call.
pub fn attach_parent_console() -> bool {
    let stdout_valid = configured_handle(STD_OUTPUT_HANDLE).is_some();
    let stderr_valid = configured_handle(STD_ERROR_HANDLE).is_some();
    let stdin_valid = configured_handle(STD_INPUT_HANDLE).is_some();
    // SAFETY: AttachConsole takes a constant process selector and no pointers. It fails without
    // side effects when the process already has a console.
    let attach_ok = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_ok();
    // SAFETY: GetConsoleWindow takes no arguments and returns null when there is no console.
    let attached = attach_ok || !unsafe { GetConsoleWindow() }.0.is_null();
    if !stdout_valid && let Some(handle) = open_console_device("CONOUT$", GENERIC_WRITE.0) {
        // SAFETY: SetStdHandle only stores the handle value for this process.
        let _ = unsafe { SetStdHandle(STD_OUTPUT_HANDLE, handle) };
    }
    if !stderr_valid && let Some(handle) = open_console_device("CONOUT$", GENERIC_WRITE.0) {
        // SAFETY: SetStdHandle only stores the handle value for this process.
        let _ = unsafe { SetStdHandle(STD_ERROR_HANDLE, handle) };
    }
    if !stdin_valid
        && let Some(handle) = open_console_device("CONIN$", GENERIC_READ.0 | GENERIC_WRITE.0)
    {
        // SAFETY: SetStdHandle only stores the handle value for this process.
        let _ = unsafe { SetStdHandle(STD_INPUT_HANDLE, handle) };
    }
    attached
}
