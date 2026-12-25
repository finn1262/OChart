//! Small, crash-safe filesystem helpers shared by the store and export code.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::error::StorageError;

/// Writes `bytes` to `path` (create or truncate) and flushes them to stable storage.
pub(crate) fn write_synced(path: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    let result = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    result.map_err(|source| StorageError::io(path, source))
}

/// Appends `bytes` to `path` (creating it when missing) and flushes them to stable storage.
pub(crate) fn append_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Returns the sibling temporary path used for atomic replacement of `path`.
pub(crate) fn temp_path_for(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".tmp");
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(name),
        _ => PathBuf::from(name),
    }
}

/// Atomically replaces `path` with `bytes`: write a sibling temp file, `sync_all`, then rename.
///
/// A leftover temp file from a crash is harmless and is cleaned up by the store on open.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    let temp = temp_path_for(path);
    write_synced(&temp, bytes)?;
    if let Err(source) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(StorageError::io(path, source));
    }
    Ok(())
}
