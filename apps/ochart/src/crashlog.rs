//! Local-only crash and error log writer.
//!
//! Crash logs are written **only** to `%LOCALAPPDATA%\OChart\logs\` (the app data folder) and
//! are never uploaded, sent or shared automatically; OChart has no telemetry. A log entry holds
//! the UTC timestamp, app version, thread name, panic location and panic message. Environment
//! variables, command-line arguments, file contents and market data are never collected.
//! Before anything is written, the text is sanitized: credential-looking fragments (`secret`,
//! `token`, `password`, `passwd`, `api_key`/`apikey`, `authorization`, `webhook`) in
//! unquoted, quoted (`token="..."`), spaced (`password = "..."`) and JSON key/value
//! (`"api_key": "..."`) forms have their values replaced with `[redacted]`, and absolute
//! Windows paths (drive-letter or UNC roots) are replaced with `[path]`. Relative source
//! locations such as `apps/ochart/src/main.rs:10:5` are kept for diagnosis.
//!
//! [`install_panic_hook`] installs a `std::panic::set_hook` writer used by the real desktop
//! binary. [`write_crash_log`] is the pure, testable helper behind it.

use std::fs;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ochart_core::civil::TimeZone;

use crate::state::APP_VERSION;

/// Directory name under the app data root that holds local crash/error logs.
pub const LOGS_DIR_NAME: &str = "logs";
/// Maximum number of bytes kept from a panic message before redaction.
const MAX_MESSAGE_BYTES: usize = 2_000;
/// Maximum number of bytes kept from the panic location.
const MAX_LOCATION_BYTES: usize = 400;
/// ASCII double-quote byte.
const DOUBLE_QUOTE: u8 = b'"';
/// ASCII single-quote (apostrophe) byte.
const SINGLE_QUOTE: u8 = 39;

static LOGS_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Returns the local logs directory for an app data root (`<root>/logs`).
pub fn logs_dir(app_data_root: &Path) -> PathBuf {
    app_data_root.join(LOGS_DIR_NAME)
}

/// Replaces absolute Windows paths (drive-letter roots such as `C:\Users\...` and UNC roots
/// such as `\\\\server\\share\`) with `[path]`.
///
/// Relative paths (for example source locations like `apps/ochart/src/main.rs:10:5`) are kept.
pub fn redact_absolute_paths(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        let previous_ok = index == 0 || !bytes[index - 1].is_ascii_alphanumeric();
        let drive_root = byte.is_ascii_alphabetic()
            && index + 2 < bytes.len()
            && bytes[index + 1] == b':'
            && (bytes[index + 2] == b'\\' || bytes[index + 2] == b'/')
            && previous_ok;
        let unc_root =
            byte == b'\\' && index + 1 < bytes.len() && bytes[index + 1] == b'\\' && previous_ok;
        if drive_root || unc_root {
            let mut end = if drive_root { index + 3 } else { index + 2 };
            while end < bytes.len() {
                let current = bytes[end];
                let terminator = current.is_ascii_whitespace()
                    || matches!(
                        current,
                        b',' | b';' | b')' | b']' | b'}' | b'(' | b'[' | b'{'
                    )
                    || current == DOUBLE_QUOTE
                    || current == SINGLE_QUOTE;
                if terminator {
                    break;
                }
                end += 1;
            }
            output.push_str("[path]");
            index = end;
            continue;
        }
        let character_len = text[index..].chars().next().map_or(1, char::len_utf8);
        if let Some(chunk) = text.get(index..index + character_len) {
            output.push_str(chunk);
        }
        index += character_len;
    }
    output
}

/// Redacts credential-looking fragments, absolute Windows paths and control characters.
///
/// Whenever one of the sensitive keywords (`secret`, `token`, `password`, `passwd`,
/// `api_key`, `apikey`, `authorization`, `webhook`) appears as a whole word, the value that
/// follows it is replaced with `[redacted]`. Separators (`=`, `:`, whitespace), a closing key
/// quote (JSON keys like `"api_key": "..."`) and single or double quotes around the value are
/// recognised so unquoted, quoted, spaced and JSON forms are all redacted. Control characters
/// are replaced with spaces and absolute Windows paths become `[path]`.
pub fn sanitize_log_text(text: &str) -> String {
    const KEYWORDS: [&str; 8] = [
        "secret",
        "token",
        "password",
        "passwd",
        "api_key",
        "apikey",
        "authorization",
        "webhook",
    ];
    let cleaned: String = text
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(MAX_MESSAGE_BYTES)
        .collect();
    let cleaned = redact_absolute_paths(&cleaned);
    let lower = cleaned.to_ascii_lowercase();
    let bytes = cleaned.as_bytes();
    let mut output = String::with_capacity(cleaned.len());
    let mut cursor = 0usize;
    while cursor < cleaned.len() {
        let mut hit: Option<(usize, usize)> = None;
        for keyword in KEYWORDS {
            let mut search_from = cursor;
            while let Some(relative) = lower[search_from..].find(keyword) {
                let start = search_from + relative;
                let end = start + keyword.len();
                let before_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
                let after_ok = end >= bytes.len() || !bytes[end].is_ascii_alphanumeric();
                if before_ok && after_ok {
                    if hit.is_none_or(|(best, _)| start < best) {
                        hit = Some((start, end));
                    }
                    break;
                }
                search_from = end;
            }
        }
        let Some((_start, end)) = hit else {
            output.push_str(&cleaned[cursor..]);
            break;
        };
        // Separator region: an optional closing quote of the keyword key (JSON `"api_key"`),
        // then whitespace, `=` and `:` separators.
        let mut pos = end;
        if pos < bytes.len() && (bytes[pos] == DOUBLE_QUOTE || bytes[pos] == SINGLE_QUOTE) {
            pos += 1;
        }
        while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t' | b'=' | b':') {
            pos += 1;
        }
        let mut value_start = pos;
        let mut quote: Option<u8> = None;
        if value_start < bytes.len()
            && (bytes[value_start] == DOUBLE_QUOTE || bytes[value_start] == SINGLE_QUOTE)
        {
            quote = Some(bytes[value_start]);
            value_start += 1;
        }
        let mut value_end = value_start;
        while value_end < bytes.len() {
            let current = bytes[value_end];
            if let Some(quote_byte) = quote {
                if current == quote_byte {
                    break;
                }
                if current == b'\\' && value_end + 1 < bytes.len() {
                    // Skip an escaped character inside a quoted value.
                    value_end += 2;
                    continue;
                }
            } else if current.is_ascii_whitespace()
                || matches!(
                    current,
                    b',' | b';' | b')' | b']' | b'}' | b'(' | b'[' | b'{'
                )
                || current == DOUBLE_QUOTE
                || current == SINGLE_QUOTE
            {
                break;
            }
            value_end += 1;
        }
        if value_end > value_start {
            output.push_str(&cleaned[cursor..value_start]);
            output.push_str("[redacted]");
            cursor = value_end;
        } else if pos > end {
            output.push_str(&cleaned[cursor..pos]);
            cursor = pos;
        } else {
            output.push_str(&cleaned[cursor..end]);
            cursor = end;
        }
    }
    output
}

/// Formats a crash log body without touching the filesystem.
pub fn format_crash_log(
    timestamp_ms: i64,
    thread_name: &str,
    location: &str,
    message: &str,
) -> String {
    let timestamp = TimeZone::utc().format(timestamp_ms, "%Y-%m-%dT%H:%M:%S.%fZ");
    let location = sanitize_log_text(location)
        .chars()
        .take(MAX_LOCATION_BYTES)
        .collect::<String>();
    let message = sanitize_log_text(message);
    format!(
        "OChart crash log\ntimestamp_utc: {timestamp}\nversion: {APP_VERSION}\nthread: {}\nlocation: {location}\nmessage: {message}\nnote: written locally under the OChart app data logs folder; never uploaded automatically; no environment, command-line arguments, market data or credentials are recorded; absolute paths are replaced with [path].\n",
        sanitize_log_text(thread_name)
    )
}

/// Writes a crash log under `logs_dir` and returns the created path.
///
/// The file is named `crash-YYYYMMDD-HHMMSS-mmm.log` in UTC. Existing files are never
/// overwritten: a numeric suffix is appended when needed.
pub fn write_crash_log(
    logs_dir: &Path,
    timestamp_ms: i64,
    thread_name: &str,
    location: &str,
    message: &str,
) -> Result<PathBuf, String> {
    fs::create_dir_all(logs_dir).map_err(|error| format!("cannot create logs folder: {error}"))?;
    let stamp = TimeZone::utc().format(timestamp_ms, "%Y%m%d-%H%M%S-%f");
    let text = format_crash_log(timestamp_ms, thread_name, location, message);
    let mut attempt = 0u32;
    loop {
        let name = if attempt == 0 {
            format!("crash-{stamp}.log")
        } else {
            format!("crash-{stamp}-{attempt}.log")
        };
        let path = logs_dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(text.as_bytes())
                    .map_err(|error| format!("cannot write crash log: {error}"))?;
                let _ = file.sync_all();
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                attempt = attempt.saturating_add(1);
                if attempt > 999 {
                    return Err(String::from("too many crash logs with the same timestamp"));
                }
            }
            Err(error) => {
                return Err(format!("cannot create crash log: {error}"));
            }
        }
    }
}

/// Appends one sanitized error line to `logs_dir/errors.log` (used for non-fatal local errors
/// such as a failed workspace save when the UI is still running).
pub fn append_error_log(
    logs_dir: &Path,
    timestamp_ms: i64,
    category: &str,
    detail: &str,
) -> Result<(), String> {
    fs::create_dir_all(logs_dir).map_err(|error| format!("cannot create logs folder: {error}"))?;
    let stamp = TimeZone::utc().format(timestamp_ms, "%Y-%m-%dT%H:%M:%S.%fZ");
    let line = format!(
        "{stamp} [{APP_VERSION}] {}: {}\n",
        sanitize_log_text(category),
        sanitize_log_text(detail)
    );
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(logs_dir.join("errors.log"))
        .map_err(|error| format!("cannot open error log: {error}"))?;
    file.write_all(line.as_bytes())
        .map_err(|error| format!("cannot append error log: {error}"))
}

/// Installs the process-wide panic hook writing crash logs under `logs_dir`.
///
/// The hook never uploads anything and never reads secrets: it records only the timestamp,
/// version, thread name, panic location and sanitized panic message.
pub fn install_panic_hook(logs_dir: PathBuf) {
    let _ = LOGS_DIR.set(logs_dir);
    std::panic::set_hook(Box::new(|info| {
        let Some(directory) = LOGS_DIR.get() else {
            return;
        };
        let timestamp_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0);
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("unnamed");
        let location = info
            .location()
            .map(|location| {
                format!(
                    "{}:{}:{}",
                    location.file(),
                    location.line(),
                    location.column()
                )
            })
            .unwrap_or_else(|| String::from("unknown"));
        let message = if let Some(text) = info.payload().downcast_ref::<&str>() {
            (*text).to_owned()
        } else if let Some(text) = info.payload().downcast_ref::<String>() {
            text.clone()
        } else {
            String::from("non-string panic payload")
        };
        let _ = write_crash_log(directory, timestamp_ms, thread_name, &location, &message);
    }));
}

/// Installs the panic hook for the real desktop binary using the OChart app data logs folder.
pub fn install_default_panic_hook() {
    if let Ok(root) = ochart_platform_windows::ensure_app_data_dir() {
        install_panic_hook(logs_dir(&root));
    }
}

/// Records a local error line in the default app data logs folder; ignores filesystem failures.
pub fn record_error_default(category: &str, detail: &str) {
    if let Ok(root) = ochart_platform_windows::ensure_app_data_dir() {
        let timestamp_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0);
        let _ = append_error_log(&logs_dir(&root), timestamp_ms, category, detail);
    }
}
