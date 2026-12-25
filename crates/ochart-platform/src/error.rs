//! Platform error type shared by OS service contracts.

use std::fmt;

/// Broad category of a [`PlatformError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlatformErrorKind {
    /// A caller supplied an invalid argument.
    InvalidArgument,
    /// A requested resource or item does not exist.
    NotFound,
    /// The operation is not supported on this platform or configuration.
    Unsupported,
    /// An underlying file or stream operation failed.
    Io,
    /// A Win32, COM or WinRT call failed.
    Windows,
    /// Any other platform failure.
    Other,
}

impl fmt::Display for PlatformErrorKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::InvalidArgument => "invalid argument",
            Self::NotFound => "not found",
            Self::Unsupported => "unsupported",
            Self::Io => "io error",
            Self::Windows => "windows error",
            Self::Other => "platform error",
        };
        formatter.write_str(label)
    }
}

/// Error returned by platform services (clipboard, image codec, dialogs, notifications, secrets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformError {
    kind: PlatformErrorKind,
    message: String,
}

impl PlatformError {
    /// Creates an error with the given category and message.
    pub fn new(kind: PlatformErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// Creates an [`PlatformErrorKind::InvalidArgument`] error.
    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(PlatformErrorKind::InvalidArgument, message)
    }

    /// Creates a [`PlatformErrorKind::Unsupported`] error.
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(PlatformErrorKind::Unsupported, message)
    }

    /// Creates a [`PlatformErrorKind::Windows`] error from a Win32/COM failure.
    pub fn windows(error: &dyn fmt::Display) -> Self {
        Self::new(PlatformErrorKind::Windows, error.to_string())
    }

    /// Error category.
    pub fn kind(&self) -> PlatformErrorKind {
        self.kind
    }

    /// Human-readable message without secrets or payload data.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for PlatformError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.kind, self.message)
    }
}

impl std::error::Error for PlatformError {}

impl From<std::io::Error> for PlatformError {
    fn from(error: std::io::Error) -> Self {
        Self::new(PlatformErrorKind::Io, error.to_string())
    }
}
