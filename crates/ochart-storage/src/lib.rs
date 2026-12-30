//! OChart local storage: versioned workspace schema, append-only journal, atomic snapshots,
//! crash recovery, corrupt-file quarantine, schema migrations, workspace export/import and
//! pure-Rust hashing primitives.
//!
//! The crate is deliberately small and platform-agnostic: it uses only the standard library,
//! `serde`/`serde_json` for the document format and `ochart-core` for timeframe validation. It
//! performs no network access, no UI work and no OS-specific calls beyond portable filesystem
//! operations. All behaviour is deterministic and testable with ordinary temporary directories.
//!
//! # Module map
//!
//! - [`crypto`]: own SHA-256, HMAC-SHA-256, lowercase hex encoding and constant-time comparison.
//! - [`workspace`]: public, serde-enabled workspace document schema v1 and its validation rules.
//! - [`market_serde`]: serde adapters for `ochart-core` market identity fields.
//! - [`migration`]: migration registry and the built-in v0 draft to v1 migration.
//! - [`store`]: [`WorkspaceStore`] - journal, snapshots, recovery, quarantine and compaction.
//! - [`transfer`]: workspace export/import and the Replace/Merge import modes.
//!
//! See `docs/storage.md` in the repository for the on-disk layout and recovery contract.

#![forbid(unsafe_code)]

pub mod crypto;
pub mod error;
mod fsutil;
mod market_serde;
pub mod migration;
pub mod store;
pub mod transfer;
mod validate;
pub mod workspace;

#[cfg(test)]
mod test_support;

pub use error::{StorageError, ValidationError, ValidationIssue};
pub use migration::{
    Migration, MigrationError, MigrationRegistry, document_from_slice, document_from_value,
};
pub use store::{
    MAX_RECOVERY_WARNING_BYTES, MAX_RECOVERY_WARNINGS, RecoveryReport, StoreOptions, WorkspaceStore,
};
pub use transfer::{
    ImportMode, export_workspace, export_workspace_to_bytes, import_into_document,
    import_workspace, import_workspace_from_bytes, merge_documents,
};
pub use workspace::*;
