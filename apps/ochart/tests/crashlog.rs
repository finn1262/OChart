//! Local crash-log writer tests. This file is its own test process so installing the global
//! panic hook does not affect other integration tests.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ochart::crashlog::{
    append_error_log, format_crash_log, install_panic_hook, logs_dir, sanitize_log_text,
    write_crash_log,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let index = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir()
        .join("ochart-crashlog-tests")
        .join(format!("{}-{}-{index}", std::process::id(), label));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn crash_log_writer_writes_timestamped_local_file_without_secrets() {
    let root = temp_dir("appdata");
    let dir = logs_dir(&root);
    assert_eq!(dir, root.join("logs"));
    let timestamp_ms = 1_767_225_600_000;
    let path = write_crash_log(
        &dir,
        timestamp_ms,
        "main",
        "apps/ochart/src/app.rs:10:5",
        "boom password=hunter2 token: abc123",
    )
    .expect("write crash log");
    assert!(path.starts_with(&dir), "{}", path.display());
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("crash-20260101-000000-000"), "{name}");
    assert!(name.ends_with(".log"));
    let text = fs::read_to_string(&path).expect("read crash log");
    assert!(text.contains("OChart crash log"));
    assert!(text.contains("2026-01-01T00:00:00.000Z"));
    assert!(text.contains(env!("CARGO_PKG_VERSION")));
    assert!(text.contains("apps/ochart/src/app.rs:10:5"));
    assert!(text.contains("boom"));
    assert!(!text.contains("hunter2"), "secret leaked: {text}");
    assert!(!text.contains("abc123"), "token leaked: {text}");
    assert!(text.contains("[redacted]"));
    assert!(text.contains("never uploaded automatically"));
    // A second crash in the same millisecond gets its own file rather than overwriting.
    let second = write_crash_log(&dir, timestamp_ms, "main", "loc", "again").expect("second");
    assert_ne!(path, second);
    assert!(second.exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn crash_log_helpers_sanitize_and_append_errors_locally() {
    let sanitized = sanitize_log_text("authorization: BearerSecret secret=top\nline");
    assert!(!sanitized.contains("BearerSecret"));
    assert!(!sanitized.contains("top"));
    assert!(!sanitized.contains('\n'));
    let formatted = format_crash_log(0, "ui", "file.rs:1:1", "api_key=xyz failed");
    assert!(formatted.contains("1970-01-01T00:00:00.000Z"));
    assert!(!formatted.contains("xyz"));
    let dir = temp_dir("errors");
    append_error_log(&dir, 1_000, "autosave", "disk full token=leak").expect("append");
    append_error_log(&dir, 2_000, "autosave", "second error").expect("append 2");
    let text = fs::read_to_string(dir.join("errors.log")).expect("errors log");
    assert_eq!(text.lines().count(), 2);
    assert!(!text.contains("leak"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn installed_panic_hook_writes_local_crash_log() {
    let root = temp_dir("hook");
    let dir = logs_dir(&root);
    install_panic_hook(dir.clone());
    let result = std::panic::catch_unwind(|| {
        panic!("synthetic crash token=verysecret");
    });
    assert!(result.is_err());
    let entries: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("logs dir exists after panic")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    assert_eq!(entries.len(), 1, "expected one crash log: {entries:?}");
    let text = fs::read_to_string(&entries[0]).expect("read hook log");
    assert!(text.contains("synthetic crash"));
    assert!(!text.contains("verysecret"));
    assert!(text.contains("tests\\crashlog.rs") || text.contains("tests/crashlog.rs"));
    // Logs stay inside the app data logs folder; nothing else is created in the root.
    let root_entries: Vec<_> = fs::read_dir(&root)
        .expect("root")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(root_entries, vec![String::from("logs")]);
    let _ = fs::remove_dir_all(&root);
}
