//! Win32 common file dialogs (`comdlg32` `GetOpenFileNameW` / `GetSaveFileNameW`).

use std::ffi::c_void;
use std::path::PathBuf;

use ochart_platform::FileDialogOptions;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
    OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::core::{PCWSTR, PWSTR};

/// Maximum number of UTF-16 units in the file-name buffer.
const FILE_BUFFER_UNITS: usize = 4096;

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Builds the double-null-terminated filter string expected by `OPENFILENAMEW`.
fn build_filter(options: &FileDialogOptions) -> Vec<u16> {
    let mut filter = Vec::new();
    if options.filters.is_empty() {
        filter.extend(wide_null("All files"));
        filter.extend(wide_null("*.*"));
    } else {
        for entry in &options.filters {
            filter.extend(wide_null(&entry.name));
            let patterns = if entry.patterns.is_empty() {
                "*.*".to_owned()
            } else {
                entry.patterns.join(";")
            };
            filter.extend(wide_null(&patterns));
        }
    }
    // Terminating empty pattern pair: wide_null of "" pushes one 0; push the second 0.
    filter.push(0);
    filter
}

fn copy_into_wide_buffer(text: &str, buffer: &mut [u16]) {
    let units: Vec<u16> = text
        .encode_utf16()
        .take(buffer.len().saturating_sub(1))
        .collect();
    for (slot, unit) in buffer.iter_mut().zip(units.iter()) {
        *slot = *unit;
    }
    if let Some(terminator) = buffer.get_mut(units.len()) {
        *terminator = 0;
    }
}

fn run_dialog(owner: Option<isize>, options: &FileDialogOptions, save: bool) -> Option<PathBuf> {
    let title = wide_null(&options.title);
    let initial_directory = options
        .initial_directory
        .as_ref()
        .map(|path| wide_null(&path.to_string_lossy()))
        .unwrap_or_default();
    let default_extension = options
        .default_extension
        .as_deref()
        .map(wide_null)
        .unwrap_or_default();
    let filter = build_filter(options);
    let mut file_buffer = vec![0u16; FILE_BUFFER_UNITS];
    if let Some(name) = options.default_name.as_deref() {
        copy_into_wide_buffer(name, &mut file_buffer);
    }

    let hwnd_owner = HWND(
        owner
            .filter(|handle| *handle != 0)
            .map_or(std::ptr::null_mut(), |handle| handle as *mut c_void),
    );
    let mut open = OPENFILENAMEW {
        lStructSize: u32::try_from(std::mem::size_of::<OPENFILENAMEW>()).ok()?,
        hwndOwner: hwnd_owner,
        lpstrFilter: if filter.is_empty() {
            PCWSTR::null()
        } else {
            PCWSTR(filter.as_ptr())
        },
        nFilterIndex: if options.filters.is_empty() { 0 } else { 1 },
        lpstrFile: PWSTR(file_buffer.as_mut_ptr()),
        nMaxFile: u32::try_from(file_buffer.len()).ok()?,
        lpstrInitialDir: if initial_directory.is_empty() {
            PCWSTR::null()
        } else {
            PCWSTR(initial_directory.as_ptr())
        },
        lpstrTitle: if title.len() <= 1 {
            PCWSTR::null()
        } else {
            PCWSTR(title.as_ptr())
        },
        Flags: OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY,
        lpstrDefExt: if default_extension.len() <= 1 {
            PCWSTR::null()
        } else {
            PCWSTR(default_extension.as_ptr())
        },
        ..Default::default()
    };

    let accepted = if save {
        open.Flags |= OFN_OVERWRITEPROMPT;
        // SAFETY: `open` is fully initialised and owns valid pointers to buffers that outlive
        // the modal call; GetSaveFileNameW only writes into `file_buffer`.
        unsafe { GetSaveFileNameW(&mut open) }.as_bool()
    } else {
        open.Flags |= OFN_FILEMUSTEXIST;
        // SAFETY: `open` is fully initialised and owns valid pointers to buffers that outlive
        // the modal call; GetOpenFileNameW only writes into `file_buffer`.
        unsafe { GetOpenFileNameW(&mut open) }.as_bool()
    };
    if !accepted {
        // Cancel or dialog error: callers treat both as "no file selected".
        return None;
    }
    let end = file_buffer.iter().position(|unit| *unit == 0).unwrap_or(0);
    if end == 0 {
        return None;
    }
    let path = String::from_utf16(&file_buffer[..end]).ok()?;
    let path = PathBuf::from(path);
    if path.as_os_str().is_empty() {
        None
    } else {
        Some(path)
    }
}

/// Shows a modal Open File dialog owned by `owner` (a raw window handle, or `None`).
///
/// Returns the chosen path, or `None` when the user cancels.
pub fn open_file_dialog(owner: Option<isize>, options: &FileDialogOptions) -> Option<PathBuf> {
    run_dialog(owner, options, false)
}

/// Shows a modal Save File dialog owned by `owner` (a raw window handle, or `None`).
///
/// Returns the chosen path, or `None` when the user cancels.
pub fn save_file_dialog(owner: Option<isize>, options: &FileDialogOptions) -> Option<PathBuf> {
    run_dialog(owner, options, true)
}
