//! Crash-safe workspace store: append-only journal, atomic snapshots and recovery.
//!
//! # On-disk layout
//!
//! A workspace directory holds at most four kinds of files:
//!
//! - `workspace.json` - the latest snapshot: a checksummed envelope around the workspace JSON;
//! - `workspace.json.bak` - the previous good snapshot (rotated on every snapshot);
//! - `journal.jsonl` - append-only JSON Lines journal of complete documents saved since the last
//!   snapshot;
//! - `workspace.corrupt.<n>.json` - quarantined copies of corrupt snapshot/backup files and of the
//!   pre-repair `journal.jsonl` whenever a repair discards corrupt records or unread tail bytes.
//!
//! Temporary files (`workspace.json.tmp`, `workspace.json.bak.tmp`, `journal.jsonl.tmp`) can be
//! left behind by a crash at any point; they are removed with a warning when the store is opened.
//!
//! # Durability model
//!
//! [`WorkspaceStore::save_document`] validates the document, serializes it, computes its SHA-256
//! checksum and appends one self-contained journal record (`format_version`, `sequence`,
//! `checksum`, `document`), then calls `sync_all` on the journal. Every record carries the whole
//! document, so any single record is sufficient to reconstruct the state and a corrupt record in
//! the middle of the journal never invalidates later records.
//!
//! [`WorkspaceStore::snapshot`] writes the current document to `workspace.json.tmp` and syncs it,
//! rotates the previous snapshot into `workspace.json.bak` through a synced temporary copy, renames
//! the new snapshot over `workspace.json`, and finally replaces the journal with an empty file.
//! Snapshots record the journal sequence they include: any journal record with a sequence at or
//! below the snapshot's `journal_sequence` is stale and ignored on replay. A crash between any two
//! steps therefore always recovers the latest acknowledged document.
//!
//! Saves also trigger an automatic snapshot once the journal exceeds
//! [`StoreOptions::auto_snapshot_bytes`] so the journal stays bounded. Standard library file
//! operations on Windows do not expose a directory `fsync`; file contents are synced and renames are
//! atomic replacements.
//!
//! # Recovery
//!
//! [`WorkspaceStore::open`] loads the snapshot (falling back to the backup and then to an empty
//! schema-v1 document), replays valid journal records with a sequence newer than the snapshot and
//! reports exactly what happened in a [`RecoveryReport`]. Corrupt snapshot/backup files are moved
//! aside into `workspace.corrupt.<n>.json`, never deleted. Torn, corrupt or out-of-order journal
//! records are discarded, the pre-repair journal is copied into the next quarantine slot, and the
//! journal is rewritten atomically to contain only the valid applied records so later appends stay
//! well-formed. Recovery warnings are bounded in count and length (`MAX_RECOVERY_WARNINGS`,
//! `MAX_RECOVERY_WARNING_BYTES`), repeated journal discard events are coalesced into one summary
//! and the rest are counted in `warnings_omitted`. Documents from a newer schema or envelope
//! format are rejected and the newer-version file is left untouched (never quarantined or
//! rewritten).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::crypto;
use crate::error::StorageError;
use crate::fsutil;
use crate::migration::{MigrationError, MigrationRegistry, detect_schema_version};
use crate::transfer::{ImportMode, export_workspace, import_into_document};
use crate::workspace::{
    MAX_DOCUMENT_BYTES, SCHEMA_VERSION, WorkspaceDocument, document_value_and_bytes,
    ensure_document_size,
};

/// File name of the current snapshot inside the workspace directory.
pub const SNAPSHOT_FILE: &str = "workspace.json";
/// File name of the previous snapshot inside the workspace directory.
pub const BACKUP_FILE: &str = "workspace.json.bak";
/// File name of the append-only JSONL journal inside the workspace directory.
pub const JOURNAL_FILE: &str = "journal.jsonl";
/// File name prefix of quarantined corrupt files (`workspace.corrupt.<n>.json`).
pub const CORRUPT_FILE_PREFIX: &str = "workspace.corrupt.";
/// Default cap in bytes on how much of a journal is replayed while opening a workspace.
pub const DEFAULT_JOURNAL_READ_LIMIT_BYTES: u64 = 64 * 1024 * 1024;
/// Default journal size in bytes above which [`WorkspaceStore::save_document`] takes a snapshot.
pub const DEFAULT_AUTO_SNAPSHOT_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum number of entries kept in [`RecoveryReport::warnings`].
pub const MAX_RECOVERY_WARNINGS: usize = 64;
/// Maximum length in bytes of one [`RecoveryReport::warnings`] entry (including truncation marker).
pub const MAX_RECOVERY_WARNING_BYTES: usize = 512;

const MAX_WARNING_REASON_BYTES: usize = 160;
const TEMP_SNAPSHOT_FILE: &str = "workspace.json.tmp";
const TEMP_BACKUP_FILE: &str = "workspace.json.bak.tmp";
const TEMP_JOURNAL_FILE: &str = "journal.jsonl.tmp";
const ENVELOPE_FORMAT_VERSION: u32 = 1;
const MAX_RECORD_OVERHEAD_BYTES: usize = 1024;
const MAX_QUARANTINE_SLOTS: u32 = 10_000;

/// Tunable limits for a [`WorkspaceStore`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreOptions {
    /// Maximum size in bytes of a compact serialized document. Also bounds snapshot files and
    /// journal records (plus a small envelope allowance).
    pub max_document_bytes: usize,
    /// Maximum number of journal bytes read during recovery. Larger journals are replayed from
    /// their first `journal_read_limit_bytes` bytes and the remainder is discarded with a warning.
    pub journal_read_limit_bytes: u64,
    /// Journal size in bytes at which [`WorkspaceStore::save_document`] takes a snapshot
    /// automatically. Zero disables automatic snapshots.
    pub auto_snapshot_bytes: u64,
}

impl Default for StoreOptions {
    fn default() -> Self {
        Self {
            max_document_bytes: MAX_DOCUMENT_BYTES,
            journal_read_limit_bytes: DEFAULT_JOURNAL_READ_LIMIT_BYTES,
            auto_snapshot_bytes: DEFAULT_AUTO_SNAPSHOT_BYTES,
        }
    }
}

/// Visible summary of what [`WorkspaceStore::open`] had to repair while loading a workspace.
///
/// The UI shows a recovery notice whenever [`RecoveryReport::is_clean`] returns false. All fields
/// stay bounded on untrusted input: [`RecoveryReport::warnings`] holds at most
/// [`MAX_RECOVERY_WARNINGS`] entries of at most [`MAX_RECOVERY_WARNING_BYTES`] bytes each and
/// repeated journal discard events are folded into one summary warning.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    /// True when `workspace.json` was missing or unusable and the state was loaded from
    /// `workspace.json.bak`.
    pub recovered_from_backup: bool,
    /// True when an incomplete, oversized or corrupt trailing part of the journal was discarded,
    /// or when the journal exceeded the read limit and its unread remainder was discarded.
    pub discarded_journal_tail: bool,
    /// Number of complete journal records that were discarded (corrupt, oversized or out of
    /// order). A discarded corrupt trailing record is counted here as well as in
    /// [`RecoveryReport::discarded_journal_tail`].
    pub discarded_journal_records: usize,
    /// Paths of preserved corrupt files: corrupt snapshot/backup files moved aside into
    /// `workspace.corrupt.<n>.json`, plus a copy of the pre-repair `journal.jsonl` whenever a
    /// repair discarded corrupt records or unread tail bytes.
    pub quarantined_files: Vec<PathBuf>,
    /// Human-readable warnings for the recovery notice, in the order they occurred. Bounded to at
    /// most [`MAX_RECOVERY_WARNINGS`] entries of at most [`MAX_RECOVERY_WARNING_BYTES`] bytes;
    /// untrusted error details are truncated before they are embedded.
    pub warnings: Vec<String>,
    /// Number of warning events not listed individually in [`RecoveryReport::warnings`]: warnings
    /// suppressed after the list reached [`MAX_RECOVERY_WARNINGS`], plus repeated journal discard
    /// events folded into the single coalesced summary warning.
    pub warnings_omitted: usize,
    /// True when no snapshot, backup or valid journal record could be used and a fresh default
    /// workspace was created.
    pub fresh_start: bool,
}

impl RecoveryReport {
    /// Returns true when nothing had to be repaired, quarantined or discarded.
    ///
    /// A clean first launch (`fresh_start` with no warnings, repairs or quarantine files) counts
    /// as clean: `fresh_start` is intentionally ignored here.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        !self.recovered_from_backup
            && !self.discarded_journal_tail
            && self.discarded_journal_records == 0
            && self.warnings.is_empty()
            && self.warnings_omitted == 0
            && self.quarantined_files.is_empty()
    }

    /// Appends one warning, truncating long messages and counting overflow in `warnings_omitted`.
    fn push_warning(&mut self, message: &str) {
        let message = truncate_preview(message, MAX_RECOVERY_WARNING_BYTES);
        if self.warnings.len() < MAX_RECOVERY_WARNINGS {
            self.warnings.push(message);
        } else {
            self.warnings_omitted = self.warnings_omitted.saturating_add(1);
        }
    }

    /// Appends a coalesced warning and counts the individual events it replaces as omitted.
    fn push_coalesced_warning(&mut self, message: &str, omitted_events: usize) {
        self.push_warning(message);
        self.warnings_omitted = self.warnings_omitted.saturating_add(omitted_events);
    }
}

/// Returns `value` cut to at most `max_bytes` bytes on a UTF-8 boundary, ending in `...` when it
/// was truncated.
fn truncate_preview(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let marker = if max_bytes >= 3 { "..." } else { "" };
    let budget = max_bytes.saturating_sub(marker.len());
    let mut end = 0usize;
    for (index, character) in value.char_indices() {
        let next = index + character.len_utf8();
        if next > budget {
            break;
        }
        end = next;
    }
    let mut truncated = String::with_capacity(end + marker.len());
    truncated.push_str(&value[..end]);
    truncated.push_str(marker);
    truncated
}

/// First discarded journal record and total discard count for the coalesced recovery warning.
struct DiscardSummary {
    count: usize,
    first_line: usize,
    first_reason: String,
}

/// Records one discarded journal record, remembering only the first line and a bounded reason.
fn record_discard(summary: &mut Option<DiscardSummary>, line_number: usize, reason: String) {
    match summary {
        Some(existing) => existing.count = existing.count.saturating_add(1),
        None => {
            *summary = Some(DiscardSummary {
                count: 1,
                first_line: line_number,
                first_reason: truncate_preview(&reason, MAX_WARNING_REASON_BYTES),
            });
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct SnapshotEnvelope {
    format_version: u32,
    journal_sequence: u64,
    checksum: String,
    document: Value,
}

#[derive(Debug, Serialize, Deserialize)]
struct JournalEnvelope {
    format_version: u32,
    sequence: u64,
    checksum: String,
    document: Value,
}

enum DecodeFailure {
    Invalid(String),
    UnsupportedSchemaVersion { found: u32, supported: u32 },
    UnsupportedFormatVersion { found: u32, supported: u32 },
}

struct LoadedSnapshot {
    document: WorkspaceDocument,
    journal_sequence: u64,
}

enum SnapshotLoad {
    Missing,
    Loaded(Box<LoadedSnapshot>),
    Corrupt(String),
}

struct JournalReplay {
    document: Option<WorkspaceDocument>,
    snapshot_sequence: u64,
    last_sequence: u64,
    applied_records: u64,
    journal_bytes: u64,
}

/// Crash-safe local workspace store.
///
/// The store keeps the current document in memory so readers never touch the disk. Every mutation
/// goes through [`WorkspaceStore::save_document`], which validates and journals the document;
/// [`WorkspaceStore::snapshot`] compacts the journal into an atomic snapshot with a backup copy.
#[derive(Debug)]
pub struct WorkspaceStore {
    dir: PathBuf,
    options: StoreOptions,
    document: WorkspaceDocument,
    last_sequence: u64,
    snapshot_sequence: u64,
    journal_records: u64,
    journal_bytes: u64,
    append_disabled: Option<String>,
}

impl WorkspaceStore {
    /// Opens (or initializes) the workspace store in `dir` with default [`StoreOptions`].
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Io`] when the directory or files cannot be accessed,
    /// [`StorageError::UnsupportedSchemaVersion`] or [`StorageError::UnsupportedFormatVersion`]
    /// when a file belongs to a newer build (no file is modified in that case).
    pub fn open(dir: impl AsRef<Path>) -> Result<(Self, RecoveryReport), StorageError> {
        Self::open_with_options(dir, StoreOptions::default())
    }

    /// Opens (or initializes) the workspace store in `dir` with explicit limits.
    ///
    /// On success returns the store and a [`RecoveryReport`] describing any repairs. Corrupt
    /// snapshot and backup files are quarantined; corrupt or torn journal records are discarded
    /// with warnings; files from newer schema or format versions cause an error and are left
    /// untouched.
    ///
    /// # Errors
    ///
    /// See [`WorkspaceStore::open`].
    pub fn open_with_options(
        dir: impl AsRef<Path>,
        options: StoreOptions,
    ) -> Result<(Self, RecoveryReport), StorageError> {
        let dir = dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir).map_err(|error| StorageError::io(&dir, error))?;

        let mut report = RecoveryReport::default();
        let snapshot_path = dir.join(SNAPSHOT_FILE);
        let backup_path = dir.join(BACKUP_FILE);
        let journal_path = dir.join(JOURNAL_FILE);

        // Load both snapshot candidates before mutating anything so a file from a newer build
        // (in the snapshot, the backup or the journal) aborts the open without touching files.
        let snapshot_load = load_snapshot_file(&snapshot_path, &options)?;
        let backup_load = if matches!(snapshot_load, SnapshotLoad::Loaded(_)) {
            None
        } else {
            Some(load_snapshot_file(&backup_path, &options)?)
        };

        let mut base: Option<LoadedSnapshot> = None;
        match snapshot_load {
            SnapshotLoad::Loaded(loaded) => base = Some(*loaded),
            SnapshotLoad::Missing => {}
            SnapshotLoad::Corrupt(reason) => {
                report.push_warning(&format!(
                    "{SNAPSHOT_FILE} is corrupt: {}",
                    truncate_preview(&reason, MAX_WARNING_REASON_BYTES)
                ));
                quarantine_file(&dir, &snapshot_path, &mut report)?;
            }
        }
        if base.is_none() {
            match backup_load {
                Some(SnapshotLoad::Loaded(loaded)) => {
                    report.recovered_from_backup = true;
                    report.push_warning(&format!("recovered workspace from backup {BACKUP_FILE}"));
                    base = Some(*loaded);
                }
                Some(SnapshotLoad::Corrupt(reason)) => {
                    report.push_warning(&format!(
                        "{BACKUP_FILE} is corrupt: {}",
                        truncate_preview(&reason, MAX_WARNING_REASON_BYTES)
                    ));
                    quarantine_file(&dir, &backup_path, &mut report)?;
                }
                Some(SnapshotLoad::Missing) | None => {}
            }
        }
        cleanup_temp_files(&dir, &mut report);

        let replay = replay_journal(&dir, &journal_path, base.as_ref(), &options, &mut report)?;
        let document = match replay.document {
            Some(document) => document,
            None => {
                report.fresh_start = true;
                WorkspaceDocument::default()
            }
        };

        let store = Self {
            dir,
            options,
            document,
            last_sequence: replay.last_sequence,
            snapshot_sequence: replay.snapshot_sequence,
            journal_records: replay.applied_records,
            journal_bytes: replay.journal_bytes,
            append_disabled: None,
        };
        Ok((store, report))
    }

    /// Returns the workspace directory.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Returns the limits this store was opened with.
    #[must_use]
    pub fn options(&self) -> &StoreOptions {
        &self.options
    }

    /// Returns the current in-memory document.
    #[must_use]
    pub fn document(&self) -> &WorkspaceDocument {
        &self.document
    }

    /// Sequence number of the last journal record or snapshot reflected by the store.
    #[must_use]
    pub fn last_sequence(&self) -> u64 {
        self.last_sequence
    }

    /// Journal sequence included in the on-disk snapshot.
    #[must_use]
    pub fn snapshot_sequence(&self) -> u64 {
        self.snapshot_sequence
    }

    /// Number of journal records not yet compacted into a snapshot.
    #[must_use]
    pub fn journal_records(&self) -> u64 {
        self.journal_records
    }

    /// Current size of `journal.jsonl` in bytes.
    #[must_use]
    pub fn journal_bytes(&self) -> u64 {
        self.journal_bytes
    }

    /// True when saved changes exist only in the journal and no snapshot contains them yet.
    #[must_use]
    pub fn has_unsnapshotted_changes(&self) -> bool {
        self.journal_records > 0
    }

    /// Validates `document`, appends it to the journal and makes it the current document.
    ///
    /// The record is flushed with `sync_all` before this function returns `Ok`. When the append
    /// fails, the in-memory document is left unchanged and the journal is truncated back to its
    /// previous length; if that repair also fails the store refuses further appends until reopened
    /// ([StorageError::AppendDisabled]).
    ///
    /// After a successful append, if the journal grew beyond [`StoreOptions::auto_snapshot_bytes`]
    /// (and that value is non-zero) a snapshot is taken automatically.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Validation`] for invalid documents, [`StorageError::SizeLimit`]
    /// when the document or its journal record exceeds the configured cap,
    /// [`StorageError::Json`] on serialization failure, [`StorageError::Io`] on journal write
    /// failure and [`StorageError::AppendDisabled`] when the store must be reopened.
    ///
    /// If the journal append succeeded but the automatic snapshot that follows failed, the
    /// snapshot error is returned even though `document` is already durably journaled and is now
    /// the store's current document. Callers must not treat that error as "not saved".
    pub fn save_document(&mut self, document: &WorkspaceDocument) -> Result<(), StorageError> {
        if let Some(reason) = &self.append_disabled {
            return Err(StorageError::AppendDisabled {
                reason: reason.clone(),
            });
        }
        document.validate()?;
        let (value, canonical) = document_value_and_bytes(document)?;
        ensure_document_size(canonical.len(), self.options.max_document_bytes)?;
        let checksum = crypto::sha256_hex(&canonical);
        let sequence =
            self.last_sequence
                .checked_add(1)
                .ok_or_else(|| StorageError::AppendDisabled {
                    reason: "journal sequence number exhausted".to_owned(),
                })?;
        let envelope = JournalEnvelope {
            format_version: ENVELOPE_FORMAT_VERSION,
            sequence,
            checksum,
            document: value,
        };
        let mut record = serde_json::to_vec(&envelope)
            .map_err(|source| StorageError::json("journal record", source))?;
        record.push(b'\n');
        let max_record = self
            .options
            .max_document_bytes
            .saturating_add(MAX_RECORD_OVERHEAD_BYTES);
        if record.len() > max_record {
            return Err(StorageError::SizeLimit {
                what: "journal record",
                bytes: record.len(),
                limit: max_record,
            });
        }

        let journal_path = self.dir.join(JOURNAL_FILE);
        let previous_len = self.journal_bytes;
        if let Err(source) = fsutil::append_synced(&journal_path, &record) {
            let repair = (|| -> io::Result<()> {
                let file = OpenOptions::new().write(true).open(&journal_path)?;
                file.set_len(previous_len)?;
                file.sync_all()
            })();
            if let Err(repair_error) = repair {
                let reason = format!(
                    "journal append failed ({source}) and truncating the journal back to {previous_len} bytes also failed ({repair_error}); reopen the workspace"
                );
                self.append_disabled = Some(reason.clone());
                return Err(StorageError::AppendDisabled { reason });
            }
            return Err(StorageError::io(&journal_path, source));
        }

        self.document = document.clone();
        self.last_sequence = sequence;
        self.journal_records += 1;
        self.journal_bytes = previous_len.saturating_add(record.len() as u64);

        if self.options.auto_snapshot_bytes > 0
            && self.journal_bytes > self.options.auto_snapshot_bytes
        {
            self.snapshot()?;
        }
        Ok(())
    }

    /// Writes an atomic snapshot of the current document and empties the journal.
    ///
    /// Steps, each durably completed before the next starts:
    ///
    /// 1. serialize and validate the current document with the journal sequence it includes;
    /// 2. write and sync `workspace.json.tmp`;
    /// 3. if `workspace.json` exists, copy it to `workspace.json.bak.tmp`, sync it and rename it
    ///    over `workspace.json.bak`;
    /// 4. rename `workspace.json.tmp` over `workspace.json`;
    /// 5. atomically replace `journal.jsonl` with an empty file.
    ///
    /// A crash at any point leaves a state that [`WorkspaceStore::open`] recovers without losing
    /// the latest acknowledged document.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Validation`] when the in-memory document is invalid,
    /// [`StorageError::SizeLimit`] when it exceeds the configured cap, [`StorageError::Json`] on
    /// serialization failure and [`StorageError::Io`] on filesystem failure.
    pub fn snapshot(&mut self) -> Result<(), StorageError> {
        let bytes = self.snapshot_bytes()?;
        let temp_path = self.dir.join(TEMP_SNAPSHOT_FILE);
        fsutil::write_synced(&temp_path, &bytes)?;
        self.rotate_backup()?;
        self.promote_snapshot_temp()?;
        self.clear_journal()?;
        self.snapshot_sequence = self.last_sequence;
        self.journal_records = 0;
        self.journal_bytes = 0;
        Ok(())
    }

    /// Exports the current document to `path` as pretty-printed workspace JSON.
    ///
    /// # Errors
    ///
    /// See [`crate::transfer::export_workspace`].
    pub fn export_to(&self, path: impl AsRef<Path>) -> Result<(), StorageError> {
        export_workspace(&self.document, path)
    }

    /// Applies `imported` to the current document with `mode` and saves the result.
    ///
    /// # Errors
    ///
    /// See [`crate::transfer::import_into_document`] and [`WorkspaceStore::save_document`].
    pub fn import(
        &mut self,
        imported: &WorkspaceDocument,
        mode: ImportMode,
    ) -> Result<(), StorageError> {
        let next = import_into_document(&self.document, imported, mode)?;
        self.save_document(&next)
    }

    /// Serializes the current document into snapshot envelope bytes.
    fn snapshot_bytes(&self) -> Result<Vec<u8>, StorageError> {
        self.document.validate()?;
        let (value, canonical) = document_value_and_bytes(&self.document)?;
        ensure_document_size(canonical.len(), self.options.max_document_bytes)?;
        let checksum = crypto::sha256_hex(&canonical);
        let envelope = SnapshotEnvelope {
            format_version: ENVELOPE_FORMAT_VERSION,
            journal_sequence: self.last_sequence,
            checksum,
            document: value,
        };
        let mut bytes = serde_json::to_vec(&envelope)
            .map_err(|source| StorageError::json("workspace snapshot", source))?;
        bytes.push(b'\n');
        let limit = self
            .options
            .max_document_bytes
            .saturating_add(MAX_RECORD_OVERHEAD_BYTES);
        if bytes.len() > limit {
            return Err(StorageError::SizeLimit {
                what: "workspace snapshot",
                bytes: bytes.len(),
                limit,
            });
        }
        Ok(bytes)
    }

    /// Copies the current snapshot to a synced temporary file and rotates it into the backup.
    fn rotate_backup(&self) -> Result<(), StorageError> {
        let snapshot_path = self.dir.join(SNAPSHOT_FILE);
        let backup_path = self.dir.join(BACKUP_FILE);
        let temp_path = self.dir.join(TEMP_BACKUP_FILE);
        if !snapshot_path.exists() {
            return Ok(());
        }
        fs::copy(&snapshot_path, &temp_path)
            .map_err(|error| StorageError::io(&temp_path, error))?;
        let file = OpenOptions::new()
            .write(true)
            .open(&temp_path)
            .map_err(|error| StorageError::io(&temp_path, error))?;
        file.sync_all()
            .map_err(|error| StorageError::io(&temp_path, error))?;
        drop(file);
        fs::rename(&temp_path, &backup_path).map_err(|error| StorageError::io(&backup_path, error))
    }

    /// Renames the synced snapshot temporary file over `workspace.json`.
    fn promote_snapshot_temp(&self) -> Result<(), StorageError> {
        let temp_path = self.dir.join(TEMP_SNAPSHOT_FILE);
        let snapshot_path = self.dir.join(SNAPSHOT_FILE);
        fs::rename(&temp_path, &snapshot_path)
            .map_err(|error| StorageError::io(&snapshot_path, error))
    }

    /// Atomically replaces the journal with an empty file.
    fn clear_journal(&self) -> Result<(), StorageError> {
        let journal_path = self.dir.join(JOURNAL_FILE);
        fsutil::write_atomic(&journal_path, &[])
    }
}

/// Removes temporary files left behind by an interrupted write, reporting each one.
fn cleanup_temp_files(dir: &Path, report: &mut RecoveryReport) {
    for name in [TEMP_SNAPSHOT_FILE, TEMP_BACKUP_FILE, TEMP_JOURNAL_FILE] {
        let path = dir.join(name);
        match fs::remove_file(&path) {
            Ok(()) => report.push_warning(&format!(
                "removed leftover temporary file {name} from an interrupted write"
            )),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => report.push_warning(&format!(
                "could not remove leftover temporary file {name}: {error}"
            )),
        }
    }
}

/// Returns the next free `workspace.corrupt.<n>.json` path in `dir`.
fn next_quarantine_path(dir: &Path, label: &str) -> Result<PathBuf, StorageError> {
    for slot in 1..=MAX_QUARANTINE_SLOTS {
        let target = dir.join(format!("{CORRUPT_FILE_PREFIX}{slot}.json"));
        if !target.exists() {
            return Ok(target);
        }
    }
    Err(StorageError::io(
        dir,
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("no free quarantine slot for {label}"),
        ),
    ))
}

/// File name of a quarantine target for warning messages.
fn quarantine_file_name(target: &Path) -> String {
    target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("a quarantine slot")
        .to_owned()
}

/// Moves a corrupt snapshot or backup file into the next free `workspace.corrupt.<n>.json` slot.
fn quarantine_file(
    dir: &Path,
    path: &Path,
    report: &mut RecoveryReport,
) -> Result<(), StorageError> {
    let label = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("workspace file");
    let target = next_quarantine_path(dir, label)?;
    let target_name = quarantine_file_name(&target);
    fs::rename(path, &target).map_err(|error| StorageError::io(path, error))?;
    report.push_warning(&format!("quarantined corrupt {label} as {target_name}"));
    report.quarantined_files.push(target);
    Ok(())
}

/// Copies the pre-repair journal into the next free `workspace.corrupt.<n>.json` slot so raw
/// discarded records and unread tail bytes stay available for inspection.
///
/// The copy is synced and only then is the caller allowed to atomically replace the journal, so a
/// crash during the copy leaves the original journal untouched. Repeated recoveries of the same
/// unchanged journal simply copy it again; quarantine files are never deleted automatically.
fn quarantine_journal_copy(
    dir: &Path,
    journal_path: &Path,
    report: &mut RecoveryReport,
) -> Result<(), StorageError> {
    let target = next_quarantine_path(dir, JOURNAL_FILE)?;
    let target_name = quarantine_file_name(&target);
    fs::copy(journal_path, &target).map_err(|error| {
        let _ = fs::remove_file(&target);
        StorageError::io(journal_path, error)
    })?;
    let sync_result = OpenOptions::new()
        .write(true)
        .open(&target)
        .and_then(|file| file.sync_all());
    if let Err(error) = sync_result {
        let _ = fs::remove_file(&target);
        return Err(StorageError::io(&target, error));
    }
    report.push_warning(&format!(
        "quarantined pre-repair {JOURNAL_FILE} (discarded or unread records) as {target_name}"
    ));
    report.quarantined_files.push(target);
    Ok(())
}

/// Reads and verifies one snapshot envelope file.
fn load_snapshot_file(path: &Path, options: &StoreOptions) -> Result<SnapshotLoad, StorageError> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(SnapshotLoad::Missing),
        Err(error) => return Err(StorageError::io(path, error)),
    };
    let limit = options
        .max_document_bytes
        .saturating_add(MAX_RECORD_OVERHEAD_BYTES);
    if metadata.len() > u64::try_from(limit).unwrap_or(u64::MAX) {
        return Ok(SnapshotLoad::Corrupt(format!(
            "file is {} bytes, exceeding the {limit} byte limit",
            metadata.len()
        )));
    }
    let bytes = fs::read(path).map_err(|error| StorageError::io(path, error))?;
    if bytes.len() > limit {
        return Ok(SnapshotLoad::Corrupt(format!(
            "file is {} bytes, exceeding the {limit} byte limit",
            bytes.len()
        )));
    }
    let envelope: SnapshotEnvelope = match serde_json::from_slice(&bytes) {
        Ok(envelope) => envelope,
        Err(error) => {
            return Ok(SnapshotLoad::Corrupt(format!(
                "not a valid workspace snapshot: {error}"
            )));
        }
    };
    if envelope.format_version != ENVELOPE_FORMAT_VERSION {
        return Err(StorageError::UnsupportedFormatVersion {
            found: envelope.format_version,
            supported: ENVELOPE_FORMAT_VERSION,
        });
    }
    match decode_document(&envelope.checksum, envelope.document) {
        Ok(document) => Ok(SnapshotLoad::Loaded(Box::new(LoadedSnapshot {
            document,
            journal_sequence: envelope.journal_sequence,
        }))),
        Err(DecodeFailure::Invalid(reason)) => Ok(SnapshotLoad::Corrupt(reason)),
        Err(DecodeFailure::UnsupportedSchemaVersion { found, supported }) => {
            Err(StorageError::UnsupportedSchemaVersion { found, supported })
        }
        Err(DecodeFailure::UnsupportedFormatVersion { found, supported }) => {
            Err(StorageError::UnsupportedFormatVersion { found, supported })
        }
    }
}

/// Verifies the checksum of an envelope document, migrates it, deserializes and validates it.
fn decode_document(checksum: &str, document: Value) -> Result<WorkspaceDocument, DecodeFailure> {
    let canonical = serde_json::to_vec(&document).map_err(|error| {
        DecodeFailure::Invalid(format!("document is not serializable: {error}"))
    })?;
    let actual = crypto::sha256_hex(&canonical);
    if !crypto::constant_time_eq(actual.as_bytes(), checksum.as_bytes()) {
        return Err(DecodeFailure::Invalid("checksum mismatch".to_owned()));
    }
    let version = detect_schema_version(&document)
        .map_err(|error| DecodeFailure::Invalid(error.to_string()))?;
    if version > SCHEMA_VERSION {
        return Err(DecodeFailure::UnsupportedSchemaVersion {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    let migrated = MigrationRegistry::builtin()
        .migrate(document)
        .map_err(|error| match error {
            MigrationError::UnsupportedVersion { found, supported } => {
                DecodeFailure::UnsupportedSchemaVersion { found, supported }
            }
            other => DecodeFailure::Invalid(format!("migration failed: {other}")),
        })?;
    let document: WorkspaceDocument = serde_json::from_value(migrated)
        .map_err(|error| DecodeFailure::Invalid(format!("invalid workspace document: {error}")))?;
    document
        .validate()
        .map_err(|error| DecodeFailure::Invalid(format!("invalid workspace document: {error}")))?;
    Ok(document)
}

/// Parses and verifies one journal line.
fn decode_journal_line(line: &[u8]) -> Result<(u64, WorkspaceDocument), DecodeFailure> {
    let envelope: JournalEnvelope = serde_json::from_slice(line)
        .map_err(|error| DecodeFailure::Invalid(format!("record is not valid JSON: {error}")))?;
    if envelope.format_version != ENVELOPE_FORMAT_VERSION {
        return Err(DecodeFailure::UnsupportedFormatVersion {
            found: envelope.format_version,
            supported: ENVELOPE_FORMAT_VERSION,
        });
    }
    let document = decode_document(&envelope.checksum, envelope.document)?;
    Ok((envelope.sequence, document))
}

/// Replays the journal on top of an optional base snapshot, repairing the journal file if needed.
///
/// When the repair discards corrupt, oversized or out-of-order records, or drops an unread tail
/// past the read limit, the pre-repair journal is first copied into the next quarantine slot and
/// reported in [`RecoveryReport::quarantined_files`]. All discarded records are folded into one
/// coalesced summary warning whose first reason is truncated to a bounded preview, so recovery
/// memory and warning count stay bounded no matter how many corrupt lines a journal contains.
fn replay_journal(
    dir: &Path,
    journal_path: &Path,
    base: Option<&LoadedSnapshot>,
    options: &StoreOptions,
    report: &mut RecoveryReport,
) -> Result<JournalReplay, StorageError> {
    let snapshot_sequence = base.map(|snapshot| snapshot.journal_sequence).unwrap_or(0);
    let mut replay = JournalReplay {
        document: base.map(|snapshot| snapshot.document.clone()),
        snapshot_sequence,
        last_sequence: snapshot_sequence,
        applied_records: 0,
        journal_bytes: 0,
    };

    let file_len = match fs::metadata(journal_path) {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(replay),
        Err(error) => return Err(StorageError::io(journal_path, error)),
    };

    let capped_len = file_len.min(options.journal_read_limit_bytes);
    let read_len = usize::try_from(capped_len).map_err(|_| {
        StorageError::io(
            journal_path,
            io::Error::new(
                io::ErrorKind::InvalidData,
                "journal is too large to read on this platform",
            ),
        )
    })?;
    let truncated_by_cap = file_len > options.journal_read_limit_bytes;
    let mut bytes = Vec::with_capacity(read_len);
    File::open(journal_path)
        .and_then(|file| file.take(capped_len).read_to_end(&mut bytes))
        .map_err(|error| StorageError::io(journal_path, error))?;
    if truncated_by_cap {
        report.discarded_journal_tail = true;
        report.push_warning(&format!(
            "{JOURNAL_FILE} is {file_len} bytes, exceeding the {} byte read limit; state was replayed from the first {read_len} bytes and the remainder was discarded",
            options.journal_read_limit_bytes
        ));
    }

    let max_record_bytes = options
        .max_document_bytes
        .saturating_add(MAX_RECORD_OVERHEAD_BYTES);
    let mut applied_lines: Vec<&[u8]> = Vec::new();
    let mut discard_summary: Option<DiscardSummary> = None;
    let mut needs_rewrite = truncated_by_cap;
    let mut line_number = 0usize;
    let mut chunks = bytes.split_inclusive(|&byte| byte == b'\n').peekable();
    while let Some(chunk) = chunks.next() {
        line_number += 1;
        let is_last_chunk = chunks.peek().is_none();
        let (line, had_newline) = match chunk.split_last() {
            Some((&b'\n', rest)) => (rest, true),
            _ => (chunk, false),
        };
        let line = line.trim_ascii();
        if line.is_empty() {
            needs_rewrite = true;
            continue;
        }
        if line.len() > max_record_bytes {
            let length = line.len();
            report.discarded_journal_records += 1;
            if is_last_chunk {
                report.discarded_journal_tail = true;
            }
            record_discard(
                &mut discard_summary,
                line_number,
                format!("record is {length} bytes, exceeding the {max_record_bytes} byte limit"),
            );
            needs_rewrite = true;
            continue;
        }
        match decode_journal_line(line) {
            Ok((sequence, document)) => {
                if sequence <= snapshot_sequence {
                    // Already included in the snapshot: a crash happened after the snapshot was
                    // promoted but before the journal was cleared. Stale records are dropped
                    // silently.
                    needs_rewrite = true;
                } else if sequence <= replay.last_sequence {
                    report.discarded_journal_records += 1;
                    if !had_newline {
                        report.discarded_journal_tail = true;
                    }
                    record_discard(
                        &mut discard_summary,
                        line_number,
                        format!(
                            "out-of-order record (sequence {sequence} is not newer than {})",
                            replay.last_sequence
                        ),
                    );
                    needs_rewrite = true;
                } else {
                    replay.document = Some(document);
                    replay.last_sequence = sequence;
                    replay.applied_records += 1;
                    applied_lines.push(line);
                    if !had_newline {
                        needs_rewrite = true;
                    }
                }
            }
            Err(DecodeFailure::UnsupportedFormatVersion { found, supported }) => {
                return Err(StorageError::UnsupportedFormatVersion { found, supported });
            }
            Err(DecodeFailure::UnsupportedSchemaVersion { found, supported }) => {
                return Err(StorageError::UnsupportedSchemaVersion { found, supported });
            }
            Err(DecodeFailure::Invalid(reason)) => {
                report.discarded_journal_records += 1;
                if is_last_chunk {
                    report.discarded_journal_tail = true;
                }
                record_discard(&mut discard_summary, line_number, reason);
                needs_rewrite = true;
            }
        }
    }

    if let Some(summary) = &discard_summary {
        let omitted_events = summary.count.saturating_sub(1);
        report.push_coalesced_warning(
            &format!(
                "discarded {} journal record(s) that were corrupt, oversized or out of order; first at line {}: {}",
                summary.count, summary.first_line, summary.first_reason
            ),
            omitted_events,
        );
    }
    if needs_rewrite {
        if truncated_by_cap || discard_summary.is_some() {
            quarantine_journal_copy(dir, journal_path, report)?;
        }
        let mut content = Vec::with_capacity(applied_lines.iter().map(|line| line.len() + 1).sum());
        for line in &applied_lines {
            content.extend_from_slice(line);
            content.push(b'\n');
        }
        fsutil::write_atomic(journal_path, &content)?;
        replay.journal_bytes = content.len() as u64;
    } else {
        replay.journal_bytes = file_len;
    }
    Ok(replay)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    use crate::test_support::{TempDir, sample_document};
    use crate::workspace::{Preferences, SeriesRef, Theme, Watchlist};

    const SNAPSHOT_CRASH_STEPS: [&str; 8] = [
        "before-temp",
        "partial-temp",
        "temp-complete",
        "partial-backup-temp",
        "backup-temp-complete",
        "backup-rotated",
        "snapshot-promoted",
        "journal-cleared",
    ];

    fn small_options() -> StoreOptions {
        StoreOptions {
            max_document_bytes: 64 * 1024,
            journal_read_limit_bytes: 1024 * 1024,
            auto_snapshot_bytes: 0,
        }
    }

    fn doc_with_theme(theme: Theme) -> WorkspaceDocument {
        WorkspaceDocument {
            preferences: Preferences {
                theme,
                ..Preferences::default()
            },
            ..WorkspaceDocument::default()
        }
    }

    fn doc_with_watchlist(id: &str, name: &str) -> WorkspaceDocument {
        WorkspaceDocument {
            watchlists: vec![Watchlist {
                id: id.into(),
                name: name.into(),
                entries: Vec::new(),
            }],
            ..WorkspaceDocument::default()
        }
    }

    fn journal_record_line(document: &WorkspaceDocument, sequence: u64) -> Vec<u8> {
        let (value, canonical) = document_value_and_bytes(document).expect("serialize document");
        let envelope = JournalEnvelope {
            format_version: ENVELOPE_FORMAT_VERSION,
            sequence,
            checksum: crypto::sha256_hex(&canonical),
            document: value,
        };
        let mut line = serde_json::to_vec(&envelope).expect("serialize journal envelope");
        line.push(b'\n');
        line
    }

    fn snapshot_envelope_bytes(document: &WorkspaceDocument, journal_sequence: u64) -> Vec<u8> {
        let (value, canonical) = document_value_and_bytes(document).expect("serialize document");
        let envelope = SnapshotEnvelope {
            format_version: ENVELOPE_FORMAT_VERSION,
            journal_sequence,
            checksum: crypto::sha256_hex(&canonical),
            document: value,
        };
        let mut bytes = serde_json::to_vec(&envelope).expect("serialize snapshot envelope");
        bytes.push(b'\n');
        bytes
    }

    fn raw_envelope_bytes(value: &Value, journal_sequence: u64) -> Vec<u8> {
        let canonical = serde_json::to_vec(value).expect("serialize value");
        let envelope = serde_json::json!({
            "format_version": ENVELOPE_FORMAT_VERSION,
            "journal_sequence": journal_sequence,
            "checksum": crypto::sha256_hex(&canonical),
            "document": value,
        });
        let mut bytes = serde_json::to_vec(&envelope).expect("serialize envelope");
        bytes.push(b'\n');
        bytes
    }

    fn raw_journal_record(value: &Value, sequence: u64) -> Vec<u8> {
        let canonical = serde_json::to_vec(value).expect("serialize value");
        let envelope = serde_json::json!({
            "format_version": ENVELOPE_FORMAT_VERSION,
            "sequence": sequence,
            "checksum": crypto::sha256_hex(&canonical),
            "document": value,
        });
        let mut bytes = serde_json::to_vec(&envelope).expect("serialize journal envelope");
        bytes.push(b'\n');
        bytes
    }

    fn journal_lines(dir: &TempDir) -> Vec<Vec<u8>> {
        match fs::read(dir.join(JOURNAL_FILE)) {
            Ok(bytes) => bytes
                .split(|&byte| byte == b'\n')
                .filter(|line| !line.is_empty())
                .map(<[u8]>::to_vec)
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    fn append_raw(dir: &TempDir, bytes: &[u8]) {
        use std::io::Write;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(JOURNAL_FILE))
            .expect("open journal for raw append");
        file.write_all(bytes).expect("append raw bytes");
        file.sync_all().expect("sync raw append");
    }

    #[test]
    fn fresh_directory_opens_default_workspace_cleanly() {
        let temp = TempDir::new("fresh");
        let workspace_dir = temp.join("nested/workspace");
        let (store, report) = WorkspaceStore::open(&workspace_dir).expect("fresh open");
        assert_eq!(store.document(), &WorkspaceDocument::default());
        assert!(report.is_clean());
        assert!(report.fresh_start);
        assert!(!report.recovered_from_backup);
        assert!(!report.discarded_journal_tail);
        assert_eq!(report.discarded_journal_records, 0);
        assert!(report.quarantined_files.is_empty());
        assert!(report.warnings.is_empty());
        assert_eq!(store.dir(), workspace_dir.as_path());
        assert_eq!(store.options(), &StoreOptions::default());
        assert_eq!(store.last_sequence(), 0);
        assert_eq!(store.snapshot_sequence(), 0);
        assert_eq!(store.journal_records(), 0);
        assert_eq!(store.journal_bytes(), 0);
        assert!(!store.has_unsnapshotted_changes());
        assert!(!workspace_dir.join(SNAPSHOT_FILE).exists());
        assert!(!workspace_dir.join(BACKUP_FILE).exists());
        assert!(!workspace_dir.join(JOURNAL_FILE).exists());

        // A directory path that is actually a file fails cleanly with an IO error.
        let blocking = temp.join("blocking-file");
        fs::write(&blocking, b"not a directory").expect("write blocking file");
        let error = WorkspaceStore::open(&blocking).expect_err("file path must fail");
        assert!(matches!(error, StorageError::Io { .. }));
    }

    #[test]
    fn save_and_reopen_replays_journal_records_in_order() {
        let dir = TempDir::new("save-replay");
        let doc_a = sample_document();
        let doc_b = doc_with_watchlist("w2", "Replay order");

        {
            let (mut store, _) =
                WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
            store.save_document(&doc_a).expect("save A");
            store.save_document(&doc_b).expect("save B");
            assert_eq!(store.document(), &doc_b);
            assert!(store.has_unsnapshotted_changes());
            assert_eq!(store.journal_records(), 2);
            assert_eq!(store.last_sequence(), 2);
            assert_eq!(store.snapshot_sequence(), 0);
            assert_eq!(
                store.journal_bytes(),
                fs::metadata(dir.join(JOURNAL_FILE))
                    .expect("metadata")
                    .len()
            );

            let lines = journal_lines(&dir);
            assert_eq!(lines.len(), 2);
            let first: JournalEnvelope = serde_json::from_slice(&lines[0]).expect("first record");
            let second: JournalEnvelope = serde_json::from_slice(&lines[1]).expect("second record");
            assert_eq!(first.format_version, 1);
            assert_eq!(first.sequence, 1);
            assert_eq!(second.sequence, 2);
            assert_eq!(first.checksum.len(), 64);
            assert!(
                first
                    .checksum
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            );
            let decoded: WorkspaceDocument =
                serde_json::from_value(second.document).expect("second record document");
            assert_eq!(decoded, doc_b);
        }

        let (mut store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_b);
        assert!(report.is_clean(), "clean replay must not warn: {report:?}");
        assert!(!report.fresh_start);
        assert_eq!(store.last_sequence(), 2);
        assert_eq!(store.snapshot_sequence(), 0);
        assert_eq!(store.journal_records(), 2);
        assert!(store.has_unsnapshotted_changes());

        let doc_c = doc_with_theme(Theme::Light);
        store.save_document(&doc_c).expect("save C");
        assert_eq!(store.last_sequence(), 3);
        drop(store);

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen 2");
        assert_eq!(store.document(), &doc_c);
        assert!(report.is_clean());
        assert_eq!(store.journal_records(), 3);
        assert_eq!(journal_lines(&dir).len(), 3);
    }

    #[test]
    fn invalid_or_oversized_documents_are_rejected_without_changing_state() {
        let dir = TempDir::new("reject-invalid");
        let doc_a = doc_with_theme(Theme::Light);
        let mut small_limit = small_options();
        let (_, a_bytes) = document_value_and_bytes(&doc_a).expect("serialize A");
        small_limit.max_document_bytes = a_bytes.len() + 16;
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_limit.clone()).expect("open");
        store.save_document(&doc_a).expect("save A");

        let mut invalid = sample_document();
        invalid.active_layout = Some("ghost".into());
        let error = store
            .save_document(&invalid)
            .expect_err("invalid document rejected");
        assert!(
            matches!(&error, StorageError::Validation(validation) if validation.has_issue_at("active_layout"))
        );
        assert_eq!(store.document(), &doc_a);
        assert_eq!(store.journal_records(), 1);
        assert_eq!(journal_lines(&dir).len(), 1);

        let oversized = sample_document();
        let error = store
            .save_document(&oversized)
            .expect_err("oversized document rejected");
        match error {
            StorageError::SizeLimit { what, limit, .. } => {
                assert_eq!(what, "workspace document");
                assert_eq!(limit, a_bytes.len() + 16);
            }
            other => panic!("unexpected error: {other}"),
        }
        assert_eq!(store.document(), &doc_a);
        assert_eq!(journal_lines(&dir).len(), 1);
        drop(store);

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_limit).expect("reopen");
        assert_eq!(store.document(), &doc_a);
        assert!(report.is_clean());
    }

    #[test]
    fn snapshot_rotates_previous_snapshot_into_backup_and_empties_journal() {
        let dir = TempDir::new("snapshot-rotate");
        let doc_a = doc_with_watchlist("w1", "A");
        let doc_b = doc_with_theme(Theme::Light);
        let doc_c = sample_document();

        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        store.snapshot().expect("snapshot A");
        let snapshot_a = fs::read(dir.join(SNAPSHOT_FILE)).expect("read snapshot A");
        assert!(
            !dir.join(BACKUP_FILE).exists(),
            "no backup on first snapshot"
        );
        assert_eq!(
            fs::metadata(dir.join(JOURNAL_FILE)).expect("journal").len(),
            0
        );
        assert_eq!(store.snapshot_sequence(), 1);
        assert_eq!(store.journal_records(), 0);
        assert_eq!(store.journal_bytes(), 0);
        assert!(!store.has_unsnapshotted_changes());
        assert_eq!(store.last_sequence(), 1);

        store.save_document(&doc_b).expect("save B");
        assert!(store.has_unsnapshotted_changes());
        store.snapshot().expect("snapshot B");
        let snapshot_b = fs::read(dir.join(SNAPSHOT_FILE)).expect("read snapshot B");
        assert_eq!(
            fs::read(dir.join(BACKUP_FILE)).expect("read backup"),
            snapshot_a
        );
        assert_eq!(
            fs::metadata(dir.join(JOURNAL_FILE)).expect("journal").len(),
            0
        );
        assert_eq!(store.snapshot_sequence(), 2);
        assert_eq!(store.journal_records(), 0);
        assert_eq!(store.journal_bytes(), 0);
        assert!(!store.has_unsnapshotted_changes());

        let envelope: SnapshotEnvelope =
            serde_json::from_slice(&snapshot_b).expect("snapshot envelope");
        assert_eq!(envelope.format_version, 1);
        assert_eq!(envelope.journal_sequence, 2);
        let decoded: WorkspaceDocument =
            serde_json::from_value(envelope.document).expect("snapshot document");
        assert_eq!(decoded, doc_b);
        for temp_name in [TEMP_SNAPSHOT_FILE, TEMP_BACKUP_FILE, TEMP_JOURNAL_FILE] {
            assert!(!dir.join(temp_name).exists(), "{temp_name} must not remain");
        }

        store.save_document(&doc_c).expect("save C");
        store.snapshot().expect("snapshot C");
        assert_eq!(
            fs::read(dir.join(BACKUP_FILE)).expect("read backup"),
            snapshot_b
        );
        drop(store);

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_c);
        assert!(report.is_clean(), "{report:?}");
        assert_eq!(store.snapshot_sequence(), 3);
        assert_eq!(store.last_sequence(), 3);
        assert_eq!(store.journal_records(), 0);
    }

    #[test]
    fn auto_snapshot_compacts_the_journal_when_the_threshold_is_reached() {
        let dir = TempDir::new("auto-snapshot");
        let options = StoreOptions {
            max_document_bytes: 64 * 1024,
            journal_read_limit_bytes: 1024 * 1024,
            auto_snapshot_bytes: 1,
        };
        let doc_a = doc_with_watchlist("w1", "A");
        let doc_b = doc_with_watchlist("w2", "B");

        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), options.clone()).expect("open");
        store.save_document(&doc_a).expect("save A");
        assert!(
            dir.join(SNAPSHOT_FILE).exists(),
            "auto snapshot after first save"
        );
        assert!(!dir.join(BACKUP_FILE).exists());
        assert_eq!(
            fs::metadata(dir.join(JOURNAL_FILE)).expect("journal").len(),
            0
        );
        assert_eq!(store.journal_records(), 0);
        assert_eq!(store.snapshot_sequence(), 1);
        assert_eq!(store.last_sequence(), 1);

        store.save_document(&doc_b).expect("save B");
        assert_eq!(
            fs::metadata(dir.join(JOURNAL_FILE)).expect("journal").len(),
            0
        );
        assert_eq!(store.snapshot_sequence(), 2);
        assert_eq!(store.last_sequence(), 2);
        drop(store);

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), options).expect("reopen");
        assert_eq!(store.document(), &doc_b);
        assert!(report.is_clean(), "{report:?}");
        let backup: SnapshotEnvelope =
            serde_json::from_slice(&fs::read(dir.join(BACKUP_FILE)).expect("read backup"))
                .expect("backup envelope");
        assert_eq!(backup.journal_sequence, 1);
        let backup_doc: WorkspaceDocument =
            serde_json::from_value(backup.document).expect("backup document");
        assert_eq!(backup_doc, doc_a);
    }

    #[test]
    fn leftover_temp_files_are_removed_with_a_visible_warning() {
        let dir = TempDir::new("leftover-temp");
        let document = doc_with_watchlist("w1", "Stable");
        {
            let (mut store, _) =
                WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
            store.save_document(&document).expect("save");
            store.snapshot().expect("snapshot");
        }
        for temp_name in [TEMP_SNAPSHOT_FILE, TEMP_BACKUP_FILE, TEMP_JOURNAL_FILE] {
            fs::write(dir.join(temp_name), b"partial temp contents").expect("write leftover temp");
        }

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &document);
        assert!(!report.is_clean());
        assert!(!report.recovered_from_backup);
        assert!(!report.fresh_start);
        assert!(!report.discarded_journal_tail);
        assert_eq!(report.discarded_journal_records, 0);
        assert!(report.quarantined_files.is_empty());
        assert_eq!(report.warnings.len(), 3);
        for temp_name in [TEMP_SNAPSHOT_FILE, TEMP_BACKUP_FILE, TEMP_JOURNAL_FILE] {
            assert!(
                report
                    .warnings
                    .iter()
                    .any(|warning| warning.contains(temp_name)),
                "missing warning for {temp_name}: {:?}",
                report.warnings
            );
            assert!(!dir.join(temp_name).exists(), "{temp_name} must be removed");
        }
    }

    #[test]
    fn torn_journal_tail_is_discarded_and_the_journal_is_repaired() {
        let dir = TempDir::new("torn-tail");
        let doc_a = doc_with_watchlist("w1", "A");
        let doc_b = doc_with_watchlist("w2", "B");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        drop(store);

        let valid_line = journal_record_line(&doc_b, 2);
        let torn = &valid_line[..valid_line.len() / 2];
        append_raw(&dir, torn);
        let before_repair = fs::read(dir.join(JOURNAL_FILE)).expect("journal before repair");

        let (mut store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_a);
        assert!(!report.is_clean());
        assert!(report.discarded_journal_tail);
        assert_eq!(report.discarded_journal_records, 1);
        assert_eq!(report.warnings_omitted, 0);
        assert_eq!(report.warnings.len(), 2, "{report:?}");
        assert!(report.warnings[0].contains("discarded 1 journal record(s)"));
        assert!(report.warnings[0].contains("first at line 2"));
        assert!(report.warnings[1].contains("quarantined pre-repair journal.jsonl"));
        assert!(report.warnings[1].contains("workspace.corrupt.1.json"));
        assert_eq!(
            report.quarantined_files,
            vec![dir.join("workspace.corrupt.1.json")]
        );
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.1.json")).expect("quarantined journal bytes"),
            before_repair,
            "the pre-repair journal including the torn tail must be preserved"
        );
        assert!(!report.fresh_start);
        assert_eq!(store.last_sequence(), 1);
        assert_eq!(store.journal_records(), 1);
        let lines = journal_lines(&dir);
        assert_eq!(
            lines.len(),
            1,
            "journal must be rewritten without the torn tail"
        );
        assert_eq!(
            lines[0],
            journal_record_line(&doc_a, 1)[..journal_record_line(&doc_a, 1).len() - 1]
        );
        assert_eq!(
            fs::read(dir.join(JOURNAL_FILE)).expect("journal bytes"),
            journal_record_line(&doc_a, 1)
        );

        // The repaired journal accepts new appends and replays them cleanly.
        store.save_document(&doc_b).expect("save B after repair");
        assert_eq!(store.last_sequence(), 2);
        drop(store);
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen 2");
        assert_eq!(store.document(), &doc_b);
        assert!(report.is_clean(), "{report:?}");
    }

    #[test]
    fn complete_journal_record_without_newline_is_accepted_and_normalized() {
        let dir = TempDir::new("no-newline");
        let doc_a = doc_with_watchlist("w1", "A");
        let doc_b = doc_with_watchlist("w2", "B");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        drop(store);

        let mut line = journal_record_line(&doc_b, 2);
        assert_eq!(line.pop(), Some(b'\n'));
        append_raw(&dir, &line);

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_b, "complete JSON record is accepted");
        assert!(
            report.is_clean(),
            "accepted record is not a warning: {report:?}"
        );
        assert!(!report.discarded_journal_tail);
        assert_eq!(store.last_sequence(), 2);
        let bytes = fs::read(dir.join(JOURNAL_FILE)).expect("journal bytes");
        assert_eq!(bytes.last(), Some(&b'\n'));
        assert_eq!(journal_lines(&dir).len(), 2);
    }

    #[test]
    fn corrupt_middle_journal_record_is_skipped_while_later_records_apply() {
        let dir = TempDir::new("corrupt-middle");
        let doc_a = doc_with_watchlist("w1", "A");
        let doc_b = doc_with_watchlist("w2", "B");
        let doc_c = doc_with_watchlist("w3", "C");
        let doc_d = doc_with_watchlist("w4", "D");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        store.save_document(&doc_b).expect("save B");
        store.save_document(&doc_c).expect("save C");
        drop(store);

        let lines = journal_lines(&dir);
        assert_eq!(lines.len(), 3);
        let mut corrupted = Vec::new();
        corrupted.extend_from_slice(&lines[0]);
        corrupted.push(b'\n');
        corrupted.extend_from_slice(b"{\"format_version\":1,\"sequence\":2,\"broken\":true}\n");
        corrupted.extend_from_slice(&lines[2]);
        corrupted.push(b'\n');
        fs::write(dir.join(JOURNAL_FILE), &corrupted).expect("write corrupted journal");

        let (mut store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_c, "later valid record wins");
        assert!(!report.is_clean());
        assert!(
            !report.discarded_journal_tail,
            "corrupt record was in the middle"
        );
        assert_eq!(report.discarded_journal_records, 1);
        assert_eq!(report.warnings_omitted, 0);
        assert_eq!(report.warnings.len(), 2, "{report:?}");
        assert!(report.warnings[0].contains("first at line 2"));
        assert!(report.warnings[1].contains("quarantined pre-repair journal.jsonl"));
        assert_eq!(
            report.quarantined_files,
            vec![dir.join("workspace.corrupt.1.json")]
        );
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.1.json")).expect("quarantined journal bytes"),
            corrupted,
            "the pre-repair journal with the corrupt middle record must be preserved"
        );
        assert_eq!(journal_lines(&dir).len(), 2);
        assert_eq!(store.journal_records(), 2);

        store.save_document(&doc_d).expect("save D");
        assert_eq!(store.last_sequence(), 4);
        drop(store);
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen 2");
        assert_eq!(store.document(), &doc_d);
        assert!(report.is_clean(), "{report:?}");
        assert_eq!(journal_lines(&dir).len(), 3);
    }

    #[test]
    fn journal_record_with_mismatched_checksum_is_discarded() {
        let dir = TempDir::new("bad-checksum");
        let doc_a = doc_with_watchlist("w1", "Alpha");
        let doc_b = doc_with_watchlist("w2", "Bravo");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        store.save_document(&doc_b).expect("save B");
        drop(store);

        let lines = journal_lines(&dir);
        assert_eq!(lines.len(), 2);
        let mut tampered = String::from_utf8(lines[1].clone()).expect("utf8 line");
        assert!(tampered.contains("Bravo"));
        tampered = tampered.replace("Bravo", "Bravi");
        let mut content = lines[0].clone();
        content.push(b'\n');
        content.extend_from_slice(tampered.as_bytes());
        content.push(b'\n');
        fs::write(dir.join(JOURNAL_FILE), &content).expect("write tampered journal");

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(
            store.document(),
            &doc_a,
            "tampered record must not be applied"
        );
        assert!(report.discarded_journal_tail);
        assert_eq!(report.discarded_journal_records, 1);
        assert_eq!(report.warnings_omitted, 0);
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("checksum mismatch"))
        );
        assert_eq!(
            report.quarantined_files,
            vec![dir.join("workspace.corrupt.1.json")]
        );
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.1.json")).expect("quarantined journal bytes"),
            content
        );
        assert_eq!(journal_lines(&dir).len(), 1);
    }

    #[test]
    fn corrupt_final_journal_record_is_discarded_as_a_tail() {
        let dir = TempDir::new("corrupt-tail");
        let doc_a = doc_with_watchlist("w1", "A");
        let doc_b = doc_with_watchlist("w2", "B");
        let doc_c = doc_with_watchlist("w3", "C");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        store.save_document(&doc_b).expect("save B");
        drop(store);

        let lines = journal_lines(&dir);
        let mut content = lines[0].clone();
        content.push(b'\n');
        content.extend_from_slice(&lines[1][..lines[1].len() - 4]);
        content.push(b'\n');
        fs::write(dir.join(JOURNAL_FILE), &content).expect("write truncated record");

        let (mut store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_a);
        assert!(report.discarded_journal_tail);
        assert_eq!(report.discarded_journal_records, 1);
        assert_eq!(report.warnings_omitted, 0);
        assert_eq!(report.warnings.len(), 2, "{report:?}");
        assert!(report.warnings[0].contains("first at line 2"));
        assert!(report.warnings[1].contains("quarantined pre-repair journal.jsonl"));
        assert_eq!(
            report.quarantined_files,
            vec![dir.join("workspace.corrupt.1.json")]
        );
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.1.json")).expect("quarantined journal bytes"),
            content
        );
        assert_eq!(journal_lines(&dir).len(), 1);
        assert_eq!(store.last_sequence(), 1);

        store.save_document(&doc_c).expect("save C");
        assert_eq!(store.last_sequence(), 2);
        drop(store);
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen 2");
        assert_eq!(store.document(), &doc_c);
        assert!(report.is_clean(), "{report:?}");
    }

    #[test]
    fn invalid_utf8_journal_tail_is_discarded() {
        let dir = TempDir::new("invalid-utf8");
        let doc_a = doc_with_watchlist("w1", "A");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        drop(store);
        append_raw(&dir, b"\xff\xfe\x00\n");

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_a);
        assert!(report.discarded_journal_tail);
        assert_eq!(report.discarded_journal_records, 1);
        assert_eq!(report.warnings_omitted, 0);
        assert_eq!(report.quarantined_files.len(), 1);
        assert_eq!(journal_lines(&dir).len(), 1);
    }

    #[test]
    fn whitespace_only_journal_lines_are_tolerated_and_cleaned() {
        let dir = TempDir::new("whitespace-lines");
        let doc_a = doc_with_watchlist("w1", "A");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        drop(store);
        append_raw(&dir, b"\n   \n\r\n");

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_a);
        assert!(report.is_clean(), "{report:?}");
        let bytes = fs::read(dir.join(JOURNAL_FILE)).expect("journal bytes");
        assert_eq!(bytes, journal_record_line(&doc_a, 1));
    }

    #[test]
    fn stale_journal_records_after_a_snapshot_are_ignored_and_cleaned() {
        let dir = TempDir::new("stale-journal");
        let doc_a = doc_with_watchlist("w1", "A");
        let doc_b = doc_with_watchlist("w2", "B");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        store.snapshot().expect("snapshot A");
        store.save_document(&doc_b).expect("save B");
        let stale_record = journal_record_line(&doc_a, 1);
        let record_b = journal_record_line(&doc_b, 2);
        store.snapshot().expect("snapshot B");
        drop(store);

        // Simulate a crash after the snapshot was promoted but before the journal was cleared.
        append_raw(&dir, &record_b);
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_b);
        assert!(
            report.is_clean(),
            "stale records are cleaned silently: {report:?}"
        );
        assert!(!report.discarded_journal_tail);
        assert_eq!(report.discarded_journal_records, 0);
        assert_eq!(
            fs::metadata(dir.join(JOURNAL_FILE)).expect("journal").len(),
            0
        );
        assert_eq!(store.journal_records(), 0);
        assert_eq!(store.last_sequence(), 2);
        assert_eq!(store.snapshot_sequence(), 2);

        // Even a stale record carrying an older sequence and document is ignored.
        append_raw(&dir, &stale_record);
        drop(store);
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen 2");
        assert_eq!(store.document(), &doc_b);
        assert!(report.is_clean(), "{report:?}");
        assert_eq!(
            fs::metadata(dir.join(JOURNAL_FILE)).expect("journal").len(),
            0
        );
    }

    #[test]
    fn corrupt_snapshot_falls_back_to_backup_and_replays_newer_journal_records() {
        let dir = TempDir::new("backup-fallback");
        let doc_a = doc_with_watchlist("w1", "A");
        let doc_b = doc_with_watchlist("w2", "B");
        let doc_c = doc_with_watchlist("w3", "C");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        store.snapshot().expect("snapshot A");
        store.save_document(&doc_b).expect("save B");
        store.snapshot().expect("snapshot B -> backup A");
        store.save_document(&doc_c).expect("save C");
        drop(store);

        let garbage = b"this is not a snapshot";
        fs::write(dir.join(SNAPSHOT_FILE), garbage).expect("corrupt snapshot");

        let (mut store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(
            store.document(),
            &doc_c,
            "backup A + journal C reconstruct the latest state"
        );
        assert!(report.recovered_from_backup);
        assert!(!report.fresh_start);
        assert!(!report.discarded_journal_tail);
        assert_eq!(report.discarded_journal_records, 0);
        assert_eq!(
            report.quarantined_files,
            vec![dir.join("workspace.corrupt.1.json")]
        );
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.1.json")).expect("quarantined"),
            garbage
        );
        assert!(!dir.join(SNAPSHOT_FILE).exists());
        let joined = report.warnings.join("\n");
        assert!(joined.contains("workspace.json is corrupt"));
        assert!(joined.contains("quarantined corrupt workspace.json as workspace.corrupt.1.json"));
        assert!(joined.contains("recovered workspace from backup workspace.json.bak"));
        assert!(!report.is_clean());
        assert_eq!(store.snapshot_sequence(), 1);
        assert_eq!(store.last_sequence(), 3);
        assert_eq!(store.journal_records(), 1);
        assert_eq!(
            store.journal_bytes(),
            journal_record_line(&doc_c, 3).len() as u64
        );

        // The store remains fully usable: the next snapshot restores workspace.json.
        store.snapshot().expect("snapshot after recovery");
        assert!(dir.join(SNAPSHOT_FILE).exists());
        assert_eq!(
            fs::metadata(dir.join(JOURNAL_FILE)).expect("journal").len(),
            0
        );
        drop(store);
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen 2");
        assert_eq!(store.document(), &doc_c);
        assert!(report.is_clean(), "{report:?}");
        // Quarantine files are never deleted by normal operation.
        assert!(dir.join("workspace.corrupt.1.json").exists());
    }

    #[test]
    fn corrupt_snapshot_without_journal_recovers_the_previous_backup() {
        let dir = TempDir::new("backup-only");
        let doc_a = doc_with_watchlist("w1", "A");
        let doc_b = doc_with_watchlist("w2", "B");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        store.snapshot().expect("snapshot A");
        store.save_document(&doc_b).expect("save B");
        store.snapshot().expect("snapshot B -> backup A");
        drop(store);

        fs::write(dir.join(SNAPSHOT_FILE), b"").expect("truncate snapshot to zero bytes");

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_a);
        assert!(report.recovered_from_backup);
        assert_eq!(report.quarantined_files.len(), 1);
        assert!(!report.fresh_start);
        assert_eq!(store.last_sequence(), 1);
        assert_eq!(store.snapshot_sequence(), 1);
        assert_eq!(store.journal_records(), 0);
        assert_eq!(store.journal_bytes(), 0);
    }

    #[test]
    fn snapshot_with_bad_checksum_is_quarantined_and_starts_fresh() {
        let dir = TempDir::new("snapshot-checksum");
        let doc = sample_document();
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc).expect("save");
        store.snapshot().expect("snapshot");
        drop(store);

        let text = fs::read_to_string(dir.join(SNAPSHOT_FILE)).expect("read snapshot");
        assert!(text.contains("BTCUSDT"));
        let tampered = text.replacen("BTCUSDT", "ETHUSDT", 1);
        fs::write(dir.join(SNAPSHOT_FILE), tampered).expect("write tampered snapshot");

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &WorkspaceDocument::default());
        assert!(report.fresh_start);
        assert!(!report.recovered_from_backup);
        assert_eq!(
            report.quarantined_files,
            vec![dir.join("workspace.corrupt.1.json")]
        );
        let joined = report.warnings.join("\n");
        assert!(joined.contains("checksum mismatch"), "{joined}");
    }

    #[test]
    fn all_corrupt_files_are_quarantined_and_numbering_continues() {
        let dir = TempDir::new("all-corrupt");
        let snapshot_garbage = b"snapshot garbage";
        let backup_garbage = b"backup garbage";
        let journal_garbage = b"journal garbage without any structure\n";
        fs::write(dir.join(SNAPSHOT_FILE), snapshot_garbage).expect("write snapshot garbage");
        fs::write(dir.join(BACKUP_FILE), backup_garbage).expect("write backup garbage");
        fs::write(dir.join(JOURNAL_FILE), journal_garbage).expect("write journal garbage");

        let (mut store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        assert_eq!(store.document(), &WorkspaceDocument::default());
        assert!(report.fresh_start);
        assert!(!report.recovered_from_backup);
        assert!(report.discarded_journal_tail);
        assert_eq!(report.discarded_journal_records, 1);
        assert_eq!(
            report.quarantined_files,
            vec![
                dir.join("workspace.corrupt.1.json"),
                dir.join("workspace.corrupt.2.json"),
                dir.join("workspace.corrupt.3.json"),
            ]
        );
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.1.json")).expect("q1"),
            snapshot_garbage
        );
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.2.json")).expect("q2"),
            backup_garbage
        );
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.3.json")).expect("q3"),
            journal_garbage,
            "the pre-repair journal must be preserved"
        );
        assert!(!dir.join(SNAPSHOT_FILE).exists());
        assert!(!dir.join(BACKUP_FILE).exists());
        assert_eq!(
            fs::metadata(dir.join(JOURNAL_FILE)).expect("journal").len(),
            0
        );
        let joined = report.warnings.join("\n");
        assert!(joined.contains("workspace.json is corrupt"));
        assert!(joined.contains("workspace.json.bak is corrupt"));
        assert!(joined.contains("discarded 1 journal record(s)"));
        assert!(joined.contains("first at line 1"));
        assert!(joined.contains("quarantined pre-repair journal.jsonl"));
        assert!(!report.is_clean());

        // After recovery the store works normally.
        let doc = sample_document();
        store.save_document(&doc).expect("save after fresh start");
        store.snapshot().expect("snapshot after fresh start");
        store
            .save_document(&doc_with_theme(Theme::Light))
            .expect("save second");
        store.snapshot().expect("snapshot second -> backup");
        drop(store);

        // A second corruption episode continues the quarantine numbering.
        fs::write(dir.join(SNAPSHOT_FILE), b"corrupt again").expect("corrupt snapshot again");
        fs::write(dir.join(BACKUP_FILE), b"corrupt backup again").expect("corrupt backup again");
        let (_store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(
            report.quarantined_files,
            vec![
                dir.join("workspace.corrupt.4.json"),
                dir.join("workspace.corrupt.5.json"),
            ]
        );
        for slot in 1..=5 {
            assert!(dir.join(&format!("workspace.corrupt.{slot}.json")).exists());
        }
    }

    #[test]
    fn journal_only_workspaces_replay_cleanly_before_the_first_snapshot() {
        // Before any snapshot is taken the journal alone is the complete durable state.
        let dir = TempDir::new("journal-only");
        let doc_a = doc_with_watchlist("w1", "A");
        let doc_b = doc_with_watchlist("w2", "B");
        {
            let (mut store, _) =
                WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
            store.save_document(&doc_a).expect("save A");
            store.save_document(&doc_b).expect("save B");
        }
        assert!(!dir.join(SNAPSHOT_FILE).exists());
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_b);
        assert!(
            report.is_clean(),
            "journal-only replay is normal: {report:?}"
        );
        assert!(!report.fresh_start);
        assert!(!report.recovered_from_backup);
        assert!(report.quarantined_files.is_empty());
        assert_eq!(store.snapshot_sequence(), 0);
        assert_eq!(store.last_sequence(), 2);
        assert_eq!(store.journal_records(), 2);
        assert!(store.has_unsnapshotted_changes());
        drop(store);

        // After a snapshot, a save and deletion of the snapshot file (no backup exists yet):
        // the journal still holds the newest record and replays it cleanly from sequence 0.
        let dir = TempDir::new("journal-only-deleted");
        let doc_c = doc_with_watchlist("w3", "C");
        {
            let (mut store, _) =
                WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
            store.save_document(&doc_a).expect("save A");
            store.snapshot().expect("snapshot A");
            store.save_document(&doc_c).expect("save C");
        }
        fs::remove_file(dir.join(SNAPSHOT_FILE)).expect("delete snapshot");
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_c);
        assert!(store.has_unsnapshotted_changes());
        assert!(report.is_clean(), "{report:?}");
        assert_eq!(store.snapshot_sequence(), 0);
        assert_eq!(store.last_sequence(), 2);
        assert_eq!(store.journal_records(), 1);
        assert!(!report.recovered_from_backup);
        assert!(!report.fresh_start);
    }

    #[test]
    fn snapshot_with_valid_checksum_but_invalid_document_is_quarantined() {
        let dir = TempDir::new("invalid-document-in-envelope");
        let mut invalid = doc_with_watchlist("w1", "A");
        invalid.active_layout = Some("ghost".into());
        let bytes = snapshot_envelope_bytes(&invalid, 0);
        fs::write(dir.join(SNAPSHOT_FILE), bytes).expect("write invalid snapshot");

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        assert_eq!(store.document(), &WorkspaceDocument::default());
        assert!(report.fresh_start);
        assert_eq!(report.quarantined_files.len(), 1);
        let joined = report.warnings.join("\n");
        assert!(joined.contains("invalid workspace document"));
        assert!(joined.contains("active_layout"));
    }

    #[test]
    fn future_schema_and_format_versions_are_rejected_without_touching_files() {
        // Future document schema version in the snapshot.
        let dir = TempDir::new("future-schema");
        let future_doc = serde_json::json!({ "schema_version": 2 });
        let snapshot = raw_envelope_bytes(&future_doc, 0);
        fs::write(dir.join(SNAPSHOT_FILE), &snapshot).expect("write future snapshot");
        let error = WorkspaceStore::open_with_options(dir.path(), small_options())
            .expect_err("future schema must be rejected");
        assert!(matches!(
            error,
            StorageError::UnsupportedSchemaVersion {
                found: 2,
                supported: 1
            }
        ));
        assert_eq!(
            fs::read(dir.join(SNAPSHOT_FILE)).expect("snapshot intact"),
            snapshot
        );
        assert!(!dir.join("workspace.corrupt.1.json").exists());

        // Future envelope format version in the snapshot.
        let dir = TempDir::new("future-format");
        let future_envelope = serde_json::to_vec(&serde_json::json!({
            "format_version": 2,
            "journal_sequence": 0,
            "checksum": "00",
            "document": {}
        }))
        .expect("serialize envelope");
        fs::write(dir.join(SNAPSHOT_FILE), &future_envelope).expect("write future envelope");
        let error = WorkspaceStore::open_with_options(dir.path(), small_options())
            .expect_err("future envelope format must be rejected");
        assert!(matches!(
            error,
            StorageError::UnsupportedFormatVersion {
                found: 2,
                supported: 1
            }
        ));
        assert_eq!(
            fs::read(dir.join(SNAPSHOT_FILE)).expect("snapshot intact"),
            future_envelope
        );

        // A valid snapshot plus a journal record carrying a future document schema version.
        let dir = TempDir::new("future-journal-schema");
        let doc_a = doc_with_watchlist("w1", "A");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        store.snapshot().expect("snapshot A");
        drop(store);
        let future_doc = serde_json::json!({ "schema_version": 7 });
        let record = raw_journal_record(&future_doc, 2);
        append_raw(&dir, &record);
        let journal_before = fs::read(dir.join(JOURNAL_FILE)).expect("journal before");
        let snapshot_before = fs::read(dir.join(SNAPSHOT_FILE)).expect("snapshot before");
        let error = WorkspaceStore::open_with_options(dir.path(), small_options())
            .expect_err("future journal schema must be rejected");
        assert!(matches!(
            error,
            StorageError::UnsupportedSchemaVersion {
                found: 7,
                supported: 1
            }
        ));
        assert_eq!(
            fs::read(dir.join(JOURNAL_FILE)).expect("journal intact"),
            journal_before
        );
        assert_eq!(
            fs::read(dir.join(SNAPSHOT_FILE)).expect("snapshot intact"),
            snapshot_before
        );

        // A journal record with a future envelope format version.
        let dir = TempDir::new("future-journal-format");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        store.snapshot().expect("snapshot A");
        drop(store);
        let future_record = serde_json::to_vec(&serde_json::json!({
            "format_version": 9,
            "sequence": 2,
            "checksum": "00",
            "document": {}
        }))
        .expect("serialize record");
        let mut future_record = future_record;
        future_record.push(b'\n');
        append_raw(&dir, &future_record);
        let journal_before = fs::read(dir.join(JOURNAL_FILE)).expect("journal before");
        let error = WorkspaceStore::open_with_options(dir.path(), small_options())
            .expect_err("future journal format must be rejected");
        assert!(matches!(
            error,
            StorageError::UnsupportedFormatVersion {
                found: 9,
                supported: 1
            }
        ));
        assert_eq!(
            fs::read(dir.join(JOURNAL_FILE)).expect("journal intact"),
            journal_before
        );

        // A future-version backup aborts the open before a corrupt snapshot is quarantined.
        let dir = TempDir::new("future-backup");
        fs::write(dir.join(SNAPSHOT_FILE), b"corrupt snapshot").expect("write corrupt snapshot");
        let future_backup = raw_envelope_bytes(&serde_json::json!({ "schema_version": 3 }), 0);
        fs::write(dir.join(BACKUP_FILE), &future_backup).expect("write future backup");
        let error = WorkspaceStore::open_with_options(dir.path(), small_options())
            .expect_err("future backup must be rejected");
        assert!(matches!(
            error,
            StorageError::UnsupportedSchemaVersion {
                found: 3,
                supported: 1
            }
        ));
        assert_eq!(
            fs::read(dir.join(SNAPSHOT_FILE)).expect("corrupt snapshot untouched"),
            b"corrupt snapshot"
        );
        assert_eq!(
            fs::read(dir.join(BACKUP_FILE)).expect("future backup untouched"),
            future_backup
        );
        assert!(!dir.join("workspace.corrupt.1.json").exists());
    }

    #[test]
    fn v0_snapshots_and_v0_journal_records_migrate_on_open() {
        let v0 = serde_json::json!({
            "preferences": { "theme": "light" },
            "watchlists": [{ "id": "w", "name": "Legacy", "symbols": ["BTCUSDT"] }],
            "layout": { "id": "main", "name": "Main", "symbol": "BTCUSDT", "panes": 2 }
        });

        // v0 document inside a checksummed snapshot envelope.
        let dir = TempDir::new("v0-snapshot");
        fs::write(dir.join(SNAPSHOT_FILE), raw_envelope_bytes(&v0, 0)).expect("write v0 snapshot");
        let (mut store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open v0");
        assert!(report.is_clean(), "{report:?}");
        assert_eq!(store.document().schema_version, 1);
        assert_eq!(store.document().preferences.theme, Theme::Light);
        assert_eq!(store.document().watchlists[0].entries[0].symbol, "BTCUSDT");
        assert_eq!(store.document().layouts[0].id, "main");
        assert_eq!(store.document().layouts[0].panes.len(), 2);
        assert_eq!(store.document().active_layout.as_deref(), Some("main"));
        store.snapshot().expect("snapshot rewrites at v1");
        drop(store);
        let (reopened, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen v1");
        assert!(report.is_clean());
        assert_eq!(reopened.document(), &store_document_snapshot(&v0));

        // v0 document inside a journal record on top of a current snapshot.
        let dir = TempDir::new("v0-journal");
        fs::write(
            dir.join(SNAPSHOT_FILE),
            snapshot_envelope_bytes(&WorkspaceDocument::default(), 0),
        )
        .expect("write default snapshot");
        append_raw(&dir, &raw_journal_record(&v0, 1));
        let (store, report) = WorkspaceStore::open_with_options(dir.path(), small_options())
            .expect("open v0 journal");
        assert!(
            report.is_clean(),
            "migrated journal record is valid: {report:?}"
        );
        assert_eq!(store.document(), &store_document_snapshot(&v0));
        assert_eq!(store.last_sequence(), 1);
        assert_eq!(store.journal_records(), 1);
    }

    /// Helper for the v0 migration test: the expected v1 document produced by the builtin migration.
    fn store_document_snapshot(v0: &Value) -> WorkspaceDocument {
        crate::migration::document_from_value(v0.clone()).expect("v0 fixture migrates")
    }

    #[test]
    fn journal_read_limit_truncates_recovery_with_a_visible_warning() {
        let dir = TempDir::new("journal-cap");
        let doc_a = doc_with_watchlist("w1", "A");
        let doc_b = doc_with_watchlist("w2", "B");
        let doc_c = doc_with_watchlist("w3", "C");
        let doc_d = doc_with_watchlist("w4", "D");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        store.save_document(&doc_b).expect("save B");
        store.save_document(&doc_c).expect("save C");
        drop(store);

        let lines = journal_lines(&dir);
        let short_line = lines.iter().map(Vec::len).min().expect("lines");
        let before_repair = fs::read(dir.join(JOURNAL_FILE)).expect("journal before repair");
        let options = StoreOptions {
            max_document_bytes: 64 * 1024,
            journal_read_limit_bytes: (short_line + 10) as u64,
            auto_snapshot_bytes: 0,
        };
        let (mut store, report) =
            WorkspaceStore::open_with_options(dir.path(), options.clone()).expect("reopen capped");
        // Read limit cuts inside the second record: only the first record can be applied.
        assert_eq!(store.document(), &doc_a);
        assert!(report.discarded_journal_tail);
        assert!(report.warnings[0].contains("read limit"), "{report:?}");
        assert!(report.warnings[1].contains("discarded 1 journal record(s)"));
        assert!(report.warnings[1].contains("first at line 2"));
        assert!(report.warnings[2].contains("quarantined pre-repair journal.jsonl"));
        assert_eq!(report.warnings.len(), 3, "{report:?}");
        assert_eq!(report.warnings_omitted, 0);
        assert_eq!(report.discarded_journal_records, 1);
        assert_eq!(
            report.quarantined_files,
            vec![dir.join("workspace.corrupt.1.json")]
        );
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.1.json")).expect("quarantined journal"),
            before_repair,
            "the full pre-repair journal including unread records must be preserved"
        );
        assert!(!report.is_clean());
        assert_eq!(store.journal_records(), 1);
        assert_eq!(store.last_sequence(), 1);
        assert_eq!(
            journal_lines(&dir).len(),
            1,
            "unread remainder is dropped from the journal"
        );

        // Appending after a capped recovery continues the sequence cleanly.
        store
            .save_document(&doc_d)
            .expect("save D after capped recovery");
        assert_eq!(store.last_sequence(), 2);
        drop(store);
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen full");
        assert_eq!(store.document(), &doc_d);
        assert!(report.is_clean(), "{report:?}");
    }

    #[test]
    fn zero_journal_read_limit_discards_the_journal_with_warnings() {
        let dir = TempDir::new("journal-cap-zero");
        let doc_a = doc_with_watchlist("w1", "A");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        drop(store);
        let before_repair = fs::read(dir.join(JOURNAL_FILE)).expect("journal before repair");

        let options = StoreOptions {
            max_document_bytes: 64 * 1024,
            journal_read_limit_bytes: 0,
            auto_snapshot_bytes: 0,
        };
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), options).expect("reopen");
        assert_eq!(store.document(), &WorkspaceDocument::default());
        assert!(report.fresh_start);
        assert!(report.discarded_journal_tail);
        assert_eq!(report.discarded_journal_records, 0);
        assert_eq!(report.warnings.len(), 2, "{report:?}");
        assert_eq!(report.warnings_omitted, 0);
        assert!(report.warnings[0].contains("read limit"));
        assert!(report.warnings[1].contains("quarantined pre-repair journal.jsonl"));
        assert_eq!(
            report.quarantined_files,
            vec![dir.join("workspace.corrupt.1.json")]
        );
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.1.json")).expect("quarantined journal"),
            before_repair
        );
        assert_eq!(
            fs::metadata(dir.join(JOURNAL_FILE)).expect("journal").len(),
            0
        );
    }

    #[test]
    fn recovery_warnings_are_bounded_for_many_corrupt_journal_lines() {
        // Without a snapshot: 100_000 tiny corrupt lines (200 KB) must not turn into 100_000
        // warning allocations; discard events are coalesced and counted.
        let dir = TempDir::new("many-corrupt-lines");
        let corrupt_lines = 100_000usize;
        let garbage = b"x\n".repeat(corrupt_lines);
        fs::write(dir.join(JOURNAL_FILE), &garbage).expect("write corrupt journal");

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &WorkspaceDocument::default());
        assert!(report.fresh_start);
        assert!(report.discarded_journal_tail);
        assert_eq!(report.discarded_journal_records, corrupt_lines);
        assert_eq!(report.warnings.len(), 2, "{report:?}");
        assert_eq!(report.warnings_omitted, corrupt_lines - 1);
        assert!(
            report
                .warnings
                .iter()
                .all(|warning| warning.len() <= MAX_RECOVERY_WARNING_BYTES)
        );
        let total_warning_bytes: usize = report.warnings.iter().map(String::len).sum();
        assert!(total_warning_bytes <= 2 * MAX_RECOVERY_WARNING_BYTES);
        assert!(report.warnings[0].contains("discarded 100000 journal record(s)"));
        assert!(report.warnings[0].contains("first at line 1"));
        assert!(report.warnings[1].contains("quarantined pre-repair journal.jsonl"));
        assert!(report.warnings[1].contains("as workspace.corrupt.1.json"));
        assert_eq!(
            report.quarantined_files,
            vec![dir.join("workspace.corrupt.1.json")]
        );
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.1.json")).expect("quarantine"),
            garbage
        );
        assert_eq!(
            fs::metadata(dir.join(JOURNAL_FILE)).expect("journal").len(),
            0
        );
        assert!(!report.is_clean());

        // With a valid snapshot and thousands of corrupt journal lines the snapshot is kept.
        let dir = TempDir::new("many-corrupt-lines-with-snapshot");
        let doc_a = sample_document();
        {
            let (mut store, _) =
                WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
            store.save_document(&doc_a).expect("save A");
            store.snapshot().expect("snapshot A");
        }
        let garbage = b"not json at all\n".repeat(5_000);
        fs::write(dir.join(JOURNAL_FILE), &garbage).expect("write corrupt journal");
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_a, "valid snapshot is kept");
        assert!(!report.fresh_start);
        assert!(report.discarded_journal_tail);
        assert_eq!(report.discarded_journal_records, 5_000);
        assert_eq!(report.warnings.len(), 2, "{report:?}");
        assert_eq!(report.warnings_omitted, 4_999);
        assert!(
            report
                .warnings
                .iter()
                .all(|warning| warning.len() <= MAX_RECOVERY_WARNING_BYTES)
        );
        assert_eq!(
            report.quarantined_files,
            vec![dir.join("workspace.corrupt.1.json")]
        );
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.1.json")).expect("quarantine"),
            garbage
        );
        assert_eq!(
            fs::metadata(dir.join(JOURNAL_FILE)).expect("journal").len(),
            0
        );
        assert_eq!(store.last_sequence(), 1);
    }

    #[test]
    fn recovery_warning_cap_and_truncation_stay_bounded() {
        let mut report = RecoveryReport::default();
        for index in 0..(MAX_RECOVERY_WARNINGS + 7) {
            report.push_warning(&format!("warning {index}"));
        }
        assert_eq!(report.warnings.len(), MAX_RECOVERY_WARNINGS);
        assert_eq!(report.warnings_omitted, 7);
        assert!(!report.is_clean());
        assert_eq!(report.warnings[0], "warning 0");
        assert_eq!(
            report.warnings[MAX_RECOVERY_WARNINGS - 1],
            format!("warning {}", MAX_RECOVERY_WARNINGS - 1)
        );

        // A coalesced summary that does not fit is dropped too, and its omitted events still count.
        report.push_coalesced_warning("summary does not fit", 42);
        assert_eq!(report.warnings.len(), MAX_RECOVERY_WARNINGS);
        assert_eq!(report.warnings_omitted, 50);

        // Multibyte messages are cut on a character boundary and stay within the byte limit.
        let mut long_report = RecoveryReport::default();
        long_report.push_warning(&"é".repeat(2_000));
        assert_eq!(long_report.warnings.len(), 1);
        assert!(long_report.warnings[0].len() <= MAX_RECOVERY_WARNING_BYTES);
        assert!(long_report.warnings[0].ends_with("..."));
        assert!(
            long_report.warnings[0]
                .chars()
                .all(|character| character == 'é' || character == '.')
        );
        assert_eq!(long_report.warnings_omitted, 0);

        assert_eq!(truncate_preview("short", 512), "short");
        assert_eq!(truncate_preview("abc", 3), "abc");
        assert_eq!(truncate_preview("abcdef", 5), "ab...");
        assert_eq!(truncate_preview("abcdef", 3), "...");
        assert_eq!(truncate_preview("abcdef", 2), "ab");
        assert_eq!(truncate_preview("ééé", 5), "é...");
    }

    #[test]
    fn untrusted_error_fragments_are_truncated_in_recovery_warnings() {
        // A record whose JSON type error embeds a 50_000-character string.
        let dir = TempDir::new("long-untrusted-reason");
        let mut line = Vec::new();
        line.extend_from_slice(br#"{"format_version":""#);
        line.extend(std::iter::repeat_n(b'a', 50_000));
        line.extend_from_slice(br#"","sequence":1,"checksum":"00","document":{}}"#);
        line.push(b'\n');
        fs::write(dir.join(JOURNAL_FILE), &line).expect("write long corrupt line");
        let long_run = "a".repeat(200);

        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &WorkspaceDocument::default());
        assert_eq!(report.discarded_journal_records, 1);
        assert_eq!(report.warnings.len(), 2, "{report:?}");
        assert_eq!(report.warnings_omitted, 0);
        assert!(report.warnings[0].contains("first at line 1"));
        assert!(
            report.warnings[0].ends_with("..."),
            "{}",
            report.warnings[0]
        );
        for warning in &report.warnings {
            assert!(
                warning.len() <= MAX_RECOVERY_WARNING_BYTES,
                "warning is {} bytes",
                warning.len()
            );
            assert!(
                !warning.contains(&long_run),
                "untrusted fragment leaked into warning: {warning}"
            );
        }

        // A single line larger than a journal record is rejected without echoing it.
        let dir = TempDir::new("oversized-corrupt-line");
        let mut line = vec![b'a'; 70_000];
        line.push(b'\n');
        fs::write(dir.join(JOURNAL_FILE), &line).expect("write oversized line");
        let (_store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(report.discarded_journal_records, 1);
        assert_eq!(report.warnings.len(), 2, "{report:?}");
        assert!(report.warnings[0].contains("exceeding the 66560 byte limit"));
        for warning in &report.warnings {
            assert!(warning.len() <= MAX_RECOVERY_WARNING_BYTES);
            assert!(!warning.contains(&long_run));
        }

        // A corrupt snapshot whose JSON error embeds a huge string is warned about with a bounded
        // preview and quarantined intact.
        let dir = TempDir::new("long-untrusted-snapshot-reason");
        let mut snapshot = Vec::new();
        snapshot.extend_from_slice(br#"{"format_version":""#);
        snapshot.extend(std::iter::repeat_n(b'a', 50_000));
        snapshot.extend_from_slice(br#"","journal_sequence":0,"checksum":"00","document":{}}"#);
        fs::write(dir.join(SNAPSHOT_FILE), &snapshot).expect("write long corrupt snapshot");
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &WorkspaceDocument::default());
        assert!(report.fresh_start);
        assert_eq!(
            report.quarantined_files,
            vec![dir.join("workspace.corrupt.1.json")]
        );
        assert_eq!(report.warnings.len(), 2, "{report:?}");
        assert!(report.warnings[0].contains("workspace.json is corrupt"));
        assert!(
            report.warnings[0].ends_with("..."),
            "{}",
            report.warnings[0]
        );
        for warning in &report.warnings {
            assert!(warning.len() <= MAX_RECOVERY_WARNING_BYTES);
            assert!(!warning.contains(&long_run));
        }
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.1.json")).expect("quarantine"),
            snapshot
        );
    }

    #[test]
    fn corrupt_journal_records_are_quarantined_before_repair_and_valid_records_survive() {
        let dir = TempDir::new("journal-quarantine");
        let doc_a = doc_with_watchlist("w1", "A");
        let doc_b = doc_with_watchlist("w2", "B");
        let doc_c = doc_with_watchlist("w3", "C");
        {
            let (mut store, _) =
                WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
            store.save_document(&doc_a).expect("save A");
            store.snapshot().expect("snapshot A");
            store.save_document(&doc_b).expect("save B");
        }
        append_raw(&dir, b"corrupt journal record\n");
        let before_repair = fs::read(dir.join(JOURNAL_FILE)).expect("journal before repair");

        let (mut store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(
            store.document(),
            &doc_b,
            "valid journal record survives the repair"
        );
        assert!(report.discarded_journal_tail);
        assert_eq!(report.discarded_journal_records, 1);
        assert_eq!(report.warnings.len(), 2, "{report:?}");
        assert_eq!(report.warnings_omitted, 0);
        assert!(report.warnings[0].contains("discarded 1 journal record(s)"));
        assert!(report.warnings[0].contains("first at line 2"));
        assert!(report.warnings[1].contains("quarantined pre-repair journal.jsonl"));
        assert!(report.warnings[1].contains("as workspace.corrupt.1.json"));
        assert_eq!(
            report.quarantined_files,
            vec![dir.join("workspace.corrupt.1.json")]
        );
        assert_eq!(
            fs::read(dir.join("workspace.corrupt.1.json")).expect("quarantine"),
            before_repair,
            "quarantine keeps both the valid record and the corrupt line"
        );
        let repaired = fs::read(dir.join(JOURNAL_FILE)).expect("repaired journal");
        assert_eq!(repaired, journal_record_line(&doc_b, 2));
        assert_eq!(store.last_sequence(), 2);
        assert_eq!(store.journal_records(), 1);

        // The repaired store keeps working and the quarantine file is left in place.
        store.save_document(&doc_c).expect("save C");
        assert_eq!(store.last_sequence(), 3);
        drop(store);
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen 2");
        assert_eq!(store.document(), &doc_c);
        assert!(report.is_clean(), "{report:?}");
        assert!(dir.join("workspace.corrupt.1.json").exists());
    }

    #[test]
    fn crash_injection_during_snapshot_at_every_step_recovers_the_latest_document() {
        let doc_a = sample_document();
        let doc_b = doc_with_watchlist("w2", "Second");
        let doc_c = doc_with_watchlist("w3", "Third");

        for (crash_step, label) in SNAPSHOT_CRASH_STEPS.iter().enumerate() {
            let label = *label;
            let dir = TempDir::new(&format!("crash-snapshot-{crash_step}"));
            let (mut store, _) =
                WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
            store.save_document(&doc_a).expect("save A");
            store.snapshot().expect("snapshot A");
            store.save_document(&doc_b).expect("save B");

            let snapshot_bytes = store.snapshot_bytes().expect("snapshot bytes");
            let snapshot_path = dir.join(SNAPSHOT_FILE);
            let temp_snapshot = dir.join(TEMP_SNAPSHOT_FILE);
            let temp_backup = dir.join(TEMP_BACKUP_FILE);
            match crash_step {
                0 => {}
                1 => crate::fsutil::write_synced(
                    &temp_snapshot,
                    &snapshot_bytes[..snapshot_bytes.len() / 2],
                )
                .expect("partial temp"),
                2 => {
                    crate::fsutil::write_synced(&temp_snapshot, &snapshot_bytes).expect("full temp")
                }
                3 => {
                    crate::fsutil::write_synced(&temp_snapshot, &snapshot_bytes)
                        .expect("full temp");
                    let current = fs::read(&snapshot_path).expect("read snapshot A");
                    crate::fsutil::write_synced(&temp_backup, &current[..current.len() / 2])
                        .expect("partial backup temp");
                }
                4 => {
                    crate::fsutil::write_synced(&temp_snapshot, &snapshot_bytes)
                        .expect("full temp");
                    let current = fs::read(&snapshot_path).expect("read snapshot A");
                    crate::fsutil::write_synced(&temp_backup, &current).expect("full backup temp");
                }
                5 => {
                    crate::fsutil::write_synced(&temp_snapshot, &snapshot_bytes)
                        .expect("full temp");
                    store.rotate_backup().expect("rotate backup");
                }
                6 => {
                    crate::fsutil::write_synced(&temp_snapshot, &snapshot_bytes)
                        .expect("full temp");
                    store.rotate_backup().expect("rotate backup");
                    store.promote_snapshot_temp().expect("promote snapshot");
                }
                _ => store.snapshot().expect("full snapshot"),
            }
            drop(store);

            let (mut recovered, report) =
                WorkspaceStore::open_with_options(dir.path(), small_options())
                    .unwrap_or_else(|error| panic!("crash at '{label}' failed to reopen: {error}"));
            assert_eq!(recovered.document(), &doc_b, "crash step '{label}'");
            assert!(!report.recovered_from_backup, "crash step '{label}'");
            assert!(!report.discarded_journal_tail, "crash step '{label}'");
            assert_eq!(report.discarded_journal_records, 0, "crash step '{label}'");
            assert!(report.quarantined_files.is_empty(), "crash step '{label}'");
            assert!(!report.fresh_start, "crash step '{label}'");
            let expects_leftover_warning = (1..=5).contains(&crash_step);
            assert_eq!(
                !report.is_clean(),
                expects_leftover_warning,
                "crash step '{label}' report: {report:?}"
            );
            if expects_leftover_warning {
                assert!(
                    report
                        .warnings
                        .iter()
                        .any(|warning| warning.contains("leftover temporary file"))
                );
            }
            assert!(
                !temp_snapshot.exists(),
                "crash step '{label}' temp snapshot removed"
            );
            assert!(
                !temp_backup.exists(),
                "crash step '{label}' temp backup removed"
            );
            let expected_journal_records = if (0..=5).contains(&crash_step) { 1 } else { 0 };
            assert_eq!(
                recovered.journal_records(),
                expected_journal_records,
                "crash step '{label}'"
            );
            if crash_step == 6 {
                // Snapshot promoted, journal clear crashed: snapshot is B and backup is A.
                let snapshot: SnapshotEnvelope =
                    serde_json::from_slice(&fs::read(&snapshot_path).expect("promoted snapshot"))
                        .expect("snapshot envelope");
                assert_eq!(snapshot.journal_sequence, 2);
                let backup: SnapshotEnvelope =
                    serde_json::from_slice(&fs::read(dir.join(BACKUP_FILE)).expect("backup"))
                        .expect("backup envelope");
                assert_eq!(backup.journal_sequence, 1);
            }

            // The recovered store keeps working: save, snapshot and reopen cleanly.
            recovered
                .save_document(&doc_c)
                .expect("save after recovery");
            assert_eq!(recovered.document(), &doc_c);
            recovered.snapshot().expect("snapshot after recovery");
            drop(recovered);
            let (final_store, final_report) =
                WorkspaceStore::open_with_options(dir.path(), small_options())
                    .expect("reopen after recovery");
            assert_eq!(final_store.document(), &doc_c, "crash step '{label}'");
            assert!(
                final_report.is_clean(),
                "crash step '{label}': {final_report:?}"
            );
        }
    }

    #[test]
    fn crash_injection_during_first_snapshot_never_loses_saved_data() {
        let doc_a = doc_with_watchlist("w1", "First");
        let doc_b = doc_with_watchlist("w2", "Second");
        let steps = [0usize, 1, 2, 5, 6, 7];
        for crash_step in steps {
            let dir = TempDir::new(&format!("crash-first-snapshot-{crash_step}"));
            let (mut store, _) =
                WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
            store.save_document(&doc_a).expect("save A");
            store.save_document(&doc_b).expect("save B");
            let snapshot_bytes = store.snapshot_bytes().expect("snapshot bytes");
            let temp_snapshot = dir.join(TEMP_SNAPSHOT_FILE);
            match crash_step {
                0 => {}
                1 => crate::fsutil::write_synced(
                    &temp_snapshot,
                    &snapshot_bytes[..snapshot_bytes.len() / 2],
                )
                .expect("partial temp"),
                2 => {
                    crate::fsutil::write_synced(&temp_snapshot, &snapshot_bytes).expect("full temp")
                }
                5 => {
                    crate::fsutil::write_synced(&temp_snapshot, &snapshot_bytes)
                        .expect("full temp");
                    store
                        .rotate_backup()
                        .expect("rotate with no previous snapshot is a no-op");
                    assert!(!dir.join(BACKUP_FILE).exists());
                }
                6 => {
                    crate::fsutil::write_synced(&temp_snapshot, &snapshot_bytes)
                        .expect("full temp");
                    store.rotate_backup().expect("rotate no-op");
                    store.promote_snapshot_temp().expect("promote");
                }
                _ => store.snapshot().expect("full snapshot"),
            }
            drop(store);

            let (recovered, report) =
                WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
            assert_eq!(recovered.document(), &doc_b, "crash step {crash_step}");
            assert!(!report.recovered_from_backup, "crash step {crash_step}");
            assert!(!report.discarded_journal_tail, "crash step {crash_step}");
            assert!(
                report.quarantined_files.is_empty(),
                "crash step {crash_step}"
            );
            assert!(
                !dir.join(BACKUP_FILE).exists(),
                "crash step {crash_step} has no backup"
            );
            let expected_records = if crash_step == 6 || crash_step == 7 {
                0
            } else {
                2
            };
            assert_eq!(
                recovered.journal_records(),
                expected_records,
                "crash step {crash_step}"
            );
        }
    }

    #[test]
    fn crash_injection_during_journal_append_preserves_previous_or_new_state() {
        let doc_a = doc_with_watchlist("w1", "Alpha");
        let doc_b = doc_with_watchlist("w2", "Bravo");
        let doc_c = doc_with_watchlist("w3", "Charlie");
        let record_b = journal_record_line(&doc_b, 2);
        let record_c = journal_record_line(&doc_c, 3);
        let half_b = &record_b[..record_b.len() / 2];
        let without_newline = &record_b[..record_b.len() - 1];
        let with_partial_c = {
            let mut bytes = record_b.clone();
            bytes.extend_from_slice(&record_c[..record_c.len() / 3]);
            bytes
        };
        type AppendCase<'a> = (
            &'a str,
            Vec<u8>,
            &'a WorkspaceDocument,
            bool,
            usize,
            usize,
            bool,
        );
        let cases: Vec<AppendCase<'_>> = vec![
            ("nothing-appended", Vec::new(), &doc_a, false, 0, 1, false),
            ("partial-record", half_b.to_vec(), &doc_a, true, 1, 1, true),
            (
                "record-without-newline",
                without_newline.to_vec(),
                &doc_b,
                false,
                0,
                2,
                false,
            ),
            (
                "record-durable",
                record_b.clone(),
                &doc_b,
                false,
                0,
                2,
                false,
            ),
            (
                "next-record-partial",
                with_partial_c,
                &doc_b,
                true,
                1,
                2,
                true,
            ),
        ];

        for (
            label,
            appended,
            expected_doc,
            expect_tail,
            expect_records_discarded,
            expected_lines,
            expect_quarantined_journal,
        ) in cases
        {
            let dir = TempDir::new(&format!("crash-journal-{label}"));
            let (mut store, _) =
                WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
            store.save_document(&doc_a).expect("save A");
            drop(store);
            append_raw(&dir, &appended);
            let before_repair = fs::read(dir.join(JOURNAL_FILE)).expect("journal before repair");

            let (mut store, report) =
                WorkspaceStore::open_with_options(dir.path(), small_options())
                    .unwrap_or_else(|error| panic!("case '{label}' failed to reopen: {error}"));
            assert_eq!(store.document(), expected_doc, "case '{label}'");
            assert_eq!(
                report.discarded_journal_tail, expect_tail,
                "case '{label}': {report:?}"
            );
            assert_eq!(
                report.discarded_journal_records, expect_records_discarded,
                "case '{label}'"
            );
            assert_eq!(journal_lines(&dir).len(), expected_lines, "case '{label}'");
            assert_eq!(report.warnings_omitted, 0, "case '{label}'");
            if expect_quarantined_journal {
                assert_eq!(report.warnings.len(), 2, "case '{label}': {report:?}");
                assert_eq!(
                    report.quarantined_files,
                    vec![dir.join("workspace.corrupt.1.json")],
                    "case '{label}'"
                );
                assert_eq!(
                    fs::read(dir.join("workspace.corrupt.1.json")).expect("quarantined journal"),
                    before_repair,
                    "case '{label}'"
                );
            } else {
                assert!(
                    report.quarantined_files.is_empty(),
                    "case '{label}': {report:?}"
                );
                assert!(report.warnings.is_empty(), "case '{label}': {report:?}");
            }
            assert!(!report.recovered_from_backup, "case '{label}'");
            assert_eq!(
                report.is_clean(),
                !expect_tail,
                "case '{label}': {report:?}"
            );
            assert_eq!(
                store.last_sequence(),
                if expected_lines == 2 { 2 } else { 1 },
                "case '{label}'"
            );

            // The repaired journal accepts the next save and replays it cleanly.
            let doc_d = doc_with_theme(Theme::Light);
            store.save_document(&doc_d).expect("save after crash");
            drop(store);
            let (reopened, final_report) =
                WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
            assert_eq!(reopened.document(), &doc_d, "case '{label}'");
            assert!(final_report.is_clean(), "case '{label}': {final_report:?}");
        }
    }

    #[test]
    fn failed_journal_append_disables_appends_until_reopened() {
        let dir = TempDir::new("append-failure");
        let doc_a = doc_with_watchlist("w1", "A");
        let doc_b = doc_with_watchlist("w2", "B");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        store.snapshot().expect("snapshot A");

        // Block the journal path with a directory so appending and repair both fail.
        fs::remove_file(dir.join(JOURNAL_FILE)).expect("remove journal");
        fs::create_dir(dir.join(JOURNAL_FILE)).expect("block journal path with directory");

        let error = store.save_document(&doc_b).expect_err("append must fail");
        assert!(
            matches!(error, StorageError::AppendDisabled { .. }),
            "unexpected error: {error}"
        );
        assert_eq!(
            store.document(),
            &doc_a,
            "in-memory state stays at the last saved document"
        );
        assert_eq!(store.last_sequence(), 1);
        assert_eq!(store.journal_records(), 0);

        let error = store
            .save_document(&doc_b)
            .expect_err("store stays disabled");
        assert!(matches!(error, StorageError::AppendDisabled { .. }));
        assert_eq!(store.document(), &doc_a);
        drop(store);

        fs::remove_dir(dir.join(JOURNAL_FILE)).expect("unblock journal path");
        let (mut store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &doc_a);
        assert!(report.is_clean(), "{report:?}");
        assert!(!dir.join(JOURNAL_FILE).exists());
        store.save_document(&doc_b).expect("save B after reopen");
        drop(store);
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen 2");
        assert_eq!(store.document(), &doc_b);
        assert!(report.is_clean(), "{report:?}");
    }

    #[test]
    fn snapshot_rejects_an_invalid_in_memory_document_without_touching_files() {
        let dir = TempDir::new("snapshot-invalid");
        let doc_a = doc_with_watchlist("w1", "A");
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&doc_a).expect("save A");
        store.snapshot().expect("snapshot A");
        let snapshot_before = fs::read(dir.join(SNAPSHOT_FILE)).expect("snapshot bytes");

        // Simulate a buggy caller that bypassed save validation and mutated the store directly.
        store.document.active_layout = Some("ghost".into());
        let error = store
            .snapshot()
            .expect_err("snapshot validates the document");
        assert!(matches!(error, StorageError::Validation(_)));
        assert_eq!(
            fs::read(dir.join(SNAPSHOT_FILE)).expect("snapshot unchanged"),
            snapshot_before
        );
        assert!(!dir.join(TEMP_SNAPSHOT_FILE).exists());
        assert_eq!(store.snapshot_sequence(), 1);
    }

    #[test]
    fn store_import_and_export_roundtrip() {
        let dir = TempDir::new("store-import");
        let current = sample_document();
        let mut imported = WorkspaceDocument::default();
        imported.watchlists.push(Watchlist {
            id: "fx".into(),
            name: "FX".into(),
            entries: vec![crate::workspace::SeriesRef {
                symbol: "EURUSD".into(),
                timeframe: "1d".into(),
                ..crate::workspace::SeriesRef::default()
            }],
        });

        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("open");
        store.save_document(&current).expect("save current");
        store.snapshot().expect("snapshot current");

        let export_path = dir.join("exported.json");
        store.export_to(&export_path).expect("export");
        assert_eq!(
            crate::transfer::import_workspace(&export_path).expect("import export"),
            current
        );

        store
            .import(&imported, ImportMode::Merge)
            .expect("merge import");
        assert_eq!(store.document().watchlists.len(), 3);
        assert_eq!(store.document().watchlists[2].id, "fx");
        let merged_doc = store.document().clone();
        drop(store);
        let (mut store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen");
        assert_eq!(store.document(), &merged_doc, "merge result persisted");
        assert!(report.is_clean(), "{report:?}");

        store
            .import(&imported, ImportMode::Replace)
            .expect("replace import");
        assert_eq!(store.document(), &imported);
        drop(store);
        let (store, report) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen 2");
        assert_eq!(store.document(), &imported);
        assert!(report.is_clean(), "{report:?}");

        // Invalid imports are rejected and leave the store untouched.
        let (mut store, _) =
            WorkspaceStore::open_with_options(dir.path(), small_options()).expect("reopen 3");
        let mut invalid = sample_document();
        invalid.active_layout = Some("ghost".into());
        assert!(matches!(
            store.import(&invalid, ImportMode::Merge),
            Err(StorageError::Validation(_))
        ));
        assert_eq!(store.document(), &imported);
    }

    /// Removes market identity fields from every object in a JSON document, reproducing a
    /// workspace written before multi-market identity existed.
    fn strip_market_identity(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.remove("market_type");
                map.remove("expiry");
                for child in map.values_mut() {
                    strip_market_identity(child);
                }
            }
            Value::Array(items) => {
                for item in items {
                    strip_market_identity(item);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn legacy_workspace_without_market_fields_loads_as_spot() {
        use ochart_core::{Expiry, MarketType};

        let dir = TempDir::new("legacy-market");
        let original = sample_document();
        let (mut legacy, _) = document_value_and_bytes(&original).expect("serialize");
        strip_market_identity(&mut legacy);
        fs::write(dir.join(SNAPSHOT_FILE), raw_envelope_bytes(&legacy, 0))
            .expect("write legacy snapshot");

        let (store, report) = WorkspaceStore::open(dir.path()).expect("open legacy workspace");
        assert!(report.is_clean(), "{report:?}");
        let loaded = store.document();
        assert_eq!(loaded, &original, "legacy records default to Spot/None");
        for series in loaded
            .watchlists
            .iter()
            .flat_map(|list| &list.entries)
            .chain(
                loaded
                    .layouts
                    .iter()
                    .flat_map(|layout| layout.panes.iter().filter_map(|pane| pane.series.as_ref())),
            )
            .chain(loaded.alerts.iter().map(|alert| &alert.series))
        {
            assert_eq!(series.market_type, MarketType::Spot);
            assert_eq!(series.expiry, None);
        }
        for drawing in &loaded.drawings {
            assert_eq!(drawing.market_type, MarketType::Spot);
            assert_eq!(drawing.expiry, None);
        }
        for alert in &loaded.alerts {
            assert_eq!(alert.market_type, MarketType::Spot);
            assert_eq!(alert.expiry, None);
        }
        assert_eq!(
            Expiry::parse("2026-03-27").expect("expiry").to_string(),
            "2026-03-27"
        );
    }

    #[test]
    fn spot_perp_and_dated_future_records_roundtrip_without_collision() {
        use ochart_core::{Expiry, MarketType};

        let dir = TempDir::new("market-identity");
        let expiry = Expiry::parse("2026-03-27").expect("expiry");
        let mut doc = WorkspaceDocument::default();
        doc.watchlists.push(Watchlist {
            id: "markets".into(),
            name: "Markets".into(),
            entries: vec![
                SeriesRef {
                    symbol: "BTCUSDT".into(),
                    venue: Some("BINANCE".into()),
                    timeframe: "1m".into(),
                    ..SeriesRef::default()
                },
                SeriesRef {
                    symbol: "BTCUSDT".into(),
                    venue: Some("BINANCE".into()),
                    timeframe: "1m".into(),
                    market_type: MarketType::Perpetual,
                    ..SeriesRef::default()
                },
                SeriesRef {
                    symbol: "BTC-27MAR26".into(),
                    venue: Some("DERIBIT".into()),
                    timeframe: "1m".into(),
                    market_type: MarketType::Future,
                    expiry: Some(expiry),
                    ..SeriesRef::default()
                },
            ],
        });
        doc.drawings.push(crate::workspace::Drawing {
            id: "perp-drawing".into(),
            tool: "trend_line".into(),
            venue: Some("BINANCE".into()),
            symbol: Some("BTCUSDT".into()),
            market_type: MarketType::Perpetual,
            ..crate::workspace::Drawing::default()
        });
        doc.alerts.push(crate::workspace::AlertRecord {
            id: "future-alert".into(),
            name: "Future alert".into(),
            series: doc.watchlists[0].entries[2].clone(),
            market_type: MarketType::Future,
            expiry: Some(expiry),
            ..crate::workspace::AlertRecord::default()
        });
        doc.validate().expect("valid multi-market document");

        let (mut store, _) = WorkspaceStore::open(dir.path()).expect("open");
        store.save_document(&doc).expect("save");
        store.snapshot().expect("snapshot");
        drop(store);

        let (store, report) = WorkspaceStore::open(dir.path()).expect("reopen");
        assert!(report.is_clean(), "{report:?}");
        assert_eq!(store.document(), &doc);
        let entries = &store.document().watchlists[0].entries;
        assert_eq!(entries[0].market_type, MarketType::Spot);
        assert_eq!(entries[1].market_type, MarketType::Perpetual);
        assert_eq!(entries[2].expiry, Some(expiry));
        assert_ne!(entries[0], entries[1]);
        assert_eq!(
            store.document().drawings[0].market_type,
            MarketType::Perpetual
        );
        assert_eq!(store.document().alerts[0].expiry, Some(expiry));
    }
}
