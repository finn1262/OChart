//! Win32 clipboard text access (`CF_UNICODETEXT`).

use std::time::Duration;

use ochart_platform::Clipboard;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;

/// Attempts to open the clipboard, retrying briefly while another process holds it.
fn open_clipboard() -> bool {
    for attempt in 0..8u64 {
        // SAFETY: a null owner associates the clipboard with the current task; CloseClipboard is
        // called for every successful open.
        if unsafe { OpenClipboard(None) }.is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2 * (attempt + 1)));
    }
    false
}

fn close_clipboard() {
    // SAFETY: paired with a successful OpenClipboard on the same thread.
    let _ = unsafe { CloseClipboard() };
}

/// Win32 Unicode-text clipboard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WindowsClipboard;

impl WindowsClipboard {
    /// Creates a clipboard handle. The clipboard is only opened for the duration of a call.
    pub const fn new() -> Self {
        Self
    }

    /// Replaces the clipboard text, returning `true` on success.
    ///
    /// The [`Clipboard::set_text`] trait method ignores the boolean; callers that need failure
    /// feedback (for example diagnostics) can call this method directly.
    pub fn try_set_text(&mut self, text: &str) -> bool {
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let Some(byte_len) = wide.len().checked_mul(2) else {
            return false;
        };
        if !open_clipboard() {
            return false;
        }
        let success = (|| -> bool {
            // SAFETY: the clipboard is open on this thread; EmptyClipboard clears it.
            if unsafe { EmptyClipboard() }.is_err() {
                return false;
            }
            // SAFETY: GMEM_MOVEABLE allocates a movable global block owned by us until
            // SetClipboardData succeeds, after which the system owns it.
            let Ok(global) = (unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) }) else {
                return false;
            };
            let target = HGLOBAL(global.0);
            // SAFETY: global is a live HGLOBAL from GlobalAlloc; GlobalLock returns a writable
            // pointer valid until GlobalUnlock.
            let pointer = unsafe { GlobalLock(target) }.cast::<u16>();
            if pointer.is_null() {
                // SAFETY: the allocation is still ours because SetClipboardData was not called.
                let _ = unsafe { GlobalFree(Some(target)) };
                return false;
            }
            // SAFETY: the global block holds exactly `wide.len()` UTF-16 units and does not
            // overlap `wide`.
            unsafe {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), pointer, wide.len());
                let _ = GlobalUnlock(target);
            }
            let handle = HANDLE(target.0);
            // SAFETY: CF_UNICODETEXT expects a global block holding a null-terminated UTF-16
            // string; on success ownership transfers to the clipboard.
            if unsafe { SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(handle)) }.is_err() {
                // SAFETY: ownership stayed with us because SetClipboardData failed.
                let _ = unsafe { GlobalFree(Some(target)) };
                return false;
            }
            true
        })();
        close_clipboard();
        success
    }
}

impl Clipboard for WindowsClipboard {
    fn get_text(&mut self) -> Option<String> {
        if !open_clipboard() {
            return None;
        }
        let result = (|| -> Option<String> {
            // SAFETY: the clipboard is open; GetClipboardData returns a borrowed handle owned by
            // the clipboard that must not be freed by the caller.
            let handle = unsafe { GetClipboardData(u32::from(CF_UNICODETEXT.0)) }.ok()?;
            if handle.0.is_null() {
                return None;
            }
            let global = HGLOBAL(handle.0);
            // SAFETY: global is the clipboard's CF_UNICODETEXT block; GlobalLock returns a read
            // pointer valid until GlobalUnlock.
            let pointer = unsafe { GlobalLock(global) }.cast::<u16>();
            if pointer.is_null() {
                return None;
            }
            // SAFETY: GlobalSize reports the block size in bytes; reading at most that many UTF-16
            // units stays inside the block.
            let size_bytes = unsafe { GlobalSize(global) };
            let max_units = size_bytes / std::mem::size_of::<u16>();
            let mut units = Vec::new();
            for index in 0..max_units {
                // SAFETY: index < max_units keeps the read inside the locked block.
                let unit = unsafe { *pointer.add(index) };
                if unit == 0 {
                    break;
                }
                units.push(unit);
            }
            // SAFETY: releases the lock taken by GlobalLock above.
            let _ = unsafe { GlobalUnlock(global) };
            String::from_utf16(&units).ok()
        })();
        close_clipboard();
        result
    }

    fn set_text(&mut self, text: &str) {
        let _ = self.try_set_text(text);
    }
}
