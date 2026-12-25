//! Error and validation-report types shared across the storage crate.

use std::fmt;
use std::io;
use std::path::PathBuf;

use crate::migration::MigrationError;

/// Convenience result alias used by the storage crate.
pub type StorageResult<T> = Result<T, StorageError>;

/// Top-level error returned by every fallible storage operation.
#[derive(Debug)]
pub enum StorageError {
    /// A filesystem operation failed.
    Io {
        /// The path the operation was working on.
        path: PathBuf,
        /// The underlying operating-system error.
        source: io::Error,
    },
    /// JSON parsing or serialization failed.
    Json {
        /// Short label describing what was being read or written.
        context: String,
        /// The underlying JSON error.
        source: serde_json::Error,
    },
    /// A workspace document violated one or more schema rules.
    Validation(ValidationError),
    /// A schema migration could not be applied.
    Migration(MigrationError),
    /// A document, record or import file exceeded its size cap.
    SizeLimit {
        /// Short label naming the limited artifact.
        what: &'static str,
        /// Actual size in bytes.
        bytes: usize,
        /// Configured or built-in limit in bytes.
        limit: usize,
    },
    /// A file uses a workspace schema newer than this build supports.
    UnsupportedSchemaVersion {
        /// Schema version found in the file.
        found: u32,
        /// Newest schema version supported by this build.
        supported: u32,
    },
    /// A storage envelope uses an on-disk format version newer than this build supports.
    UnsupportedFormatVersion {
        /// Envelope format version found in the file.
        found: u32,
        /// Envelope format version supported by this build.
        supported: u32,
    },
    /// The store can no longer append to its journal after a failed append that could not be
    /// repaired; reopen the workspace to recover.
    AppendDisabled {
        /// Why appending was disabled.
        reason: String,
    },
}

impl StorageError {
    /// Builds an IO error tagged with the path that failed.
    pub(crate) fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    /// Builds a JSON error tagged with the artifact being processed.
    pub(crate) fn json(context: impl Into<String>, source: serde_json::Error) -> Self {
        Self::Json {
            context: context.into(),
            source,
        }
    }
}

impl fmt::Display for StorageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(formatter, "IO error at {}: {source}", path.display())
            }
            Self::Json { context, source } => {
                write!(formatter, "invalid JSON in {context}: {source}")
            }
            Self::Validation(error) => write!(formatter, "{error}"),
            Self::Migration(error) => write!(formatter, "workspace migration failed: {error}"),
            Self::SizeLimit { what, bytes, limit } => {
                write!(
                    formatter,
                    "{what} is {bytes} bytes, exceeding the {limit} byte limit"
                )
            }
            Self::UnsupportedSchemaVersion { found, supported } => write!(
                formatter,
                "workspace schema version {found} is newer than the supported version {supported}"
            ),
            Self::UnsupportedFormatVersion { found, supported } => write!(
                formatter,
                "storage format version {found} is newer than the supported version {supported}"
            ),
            Self::AppendDisabled { reason } => {
                write!(formatter, "workspace store cannot append: {reason}")
            }
        }
    }
}

impl std::error::Error for StorageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Json { source, .. } => Some(source),
            Self::Validation(_) => None,
            Self::Migration(error) => Some(error),
            Self::SizeLimit { .. }
            | Self::UnsupportedSchemaVersion { .. }
            | Self::UnsupportedFormatVersion { .. }
            | Self::AppendDisabled { .. } => None,
        }
    }
}

impl From<ValidationError> for StorageError {
    fn from(error: ValidationError) -> Self {
        Self::Validation(error)
    }
}

impl From<MigrationError> for StorageError {
    fn from(error: MigrationError) -> Self {
        Self::Migration(error)
    }
}

/// A single problem found while validating a workspace document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationIssue {
    /// JSON-style path to the offending value, for example `watchlists[0].entries[2].timeframe`.
    pub path: String,
    /// Human-readable description of the rule that failed.
    pub message: String,
}

impl ValidationIssue {
    /// Creates a validation issue.
    pub fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for ValidationIssue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            formatter.write_str(&self.message)
        } else {
            write!(formatter, "{}: {}", self.path, self.message)
        }
    }
}

/// A bounded, non-empty list of validation issues.
///
/// Validation stops collecting after [`crate::workspace::MAX_REPORTED_ISSUES`] entries so that a
/// hostile file cannot force unbounded work or memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationError {
    issues: Vec<ValidationIssue>,
}

impl ValidationError {
    /// Creates a validation error from at least one issue.
    pub fn new(issues: Vec<ValidationIssue>) -> Self {
        Self { issues }
    }

    /// Returns the collected issues in document order.
    pub fn issues(&self) -> &[ValidationIssue] {
        &self.issues
    }

    /// Returns true when this error contains the given issue path.
    pub fn has_issue_at(&self, path: &str) -> bool {
        self.issues.iter().any(|issue| issue.path == path)
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "workspace validation failed")?;
        for (index, issue) in self.issues.iter().enumerate() {
            if index == 0 {
                write!(formatter, ": {issue}")?;
            } else {
                write!(formatter, "; {issue}")?;
            }
        }
        if self.issues.len() >= crate::workspace::MAX_REPORTED_ISSUES {
            write!(formatter, "; further issues omitted")?;
        }
        Ok(())
    }
}

impl std::error::Error for ValidationError {}
