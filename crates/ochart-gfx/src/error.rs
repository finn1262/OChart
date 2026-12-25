//! Graphics error vocabulary shared by every backend and the renderer.

use std::fmt;

/// Broad category of a graphics failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GfxErrorKind {
    /// The GPU device was removed or reset; the caller should rebuild the backend and retry.
    DeviceLost,
    /// The requested operation or format is not supported by this backend.
    Unsupported,
    /// Any other failure: invalid input, driver error or resource exhaustion.
    Other,
}

/// Error returned by a graphics backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GfxError {
    kind: GfxErrorKind,
    message: String,
}

impl GfxError {
    /// Creates an error with a category and a human-readable description.
    pub fn new(kind: GfxErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// Category of this failure.
    pub fn kind(&self) -> GfxErrorKind {
        self.kind
    }

    /// Human-readable description of what failed.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// True when the device was removed or reset and the backend must be recovered.
    pub fn is_device_lost(&self) -> bool {
        self.kind == GfxErrorKind::DeviceLost
    }
}

impl fmt::Display for GfxError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let category = match self.kind {
            GfxErrorKind::DeviceLost => "device lost",
            GfxErrorKind::Unsupported => "unsupported",
            GfxErrorKind::Other => "graphics error",
        };
        write!(formatter, "{category}: {}", self.message)
    }
}

impl std::error::Error for GfxError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_exposes_kind_message_and_device_lost_flag() {
        let lost = GfxError::new(GfxErrorKind::DeviceLost, "adapter removed");
        assert_eq!(lost.kind(), GfxErrorKind::DeviceLost);
        assert_eq!(lost.message(), "adapter removed");
        assert!(lost.is_device_lost());
        assert_eq!(lost.to_string(), "device lost: adapter removed");

        let unsupported = GfxError::new(GfxErrorKind::Unsupported, "no flip model");
        assert!(!unsupported.is_device_lost());
        assert_eq!(unsupported.to_string(), "unsupported: no flip model");

        let other = GfxError::new(GfxErrorKind::Other, String::from("bad frame"));
        assert!(!other.is_device_lost());
        assert_eq!(other.to_string(), "graphics error: bad frame");

        let cloned = other.clone();
        assert_eq!(cloned, other);
        let as_std: &dyn std::error::Error = &other;
        assert_eq!(as_std.to_string(), "graphics error: bad frame");
    }
}
