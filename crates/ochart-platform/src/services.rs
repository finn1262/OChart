//! OS service contracts: clock, clipboard, image codec and file dialog options.

use std::path::PathBuf;

use crate::error::PlatformError;

/// Wall-clock service returning UTC epoch milliseconds.
pub trait Clock {
    /// Current time as milliseconds since 1970-01-01T00:00:00Z.
    fn now_ms(&self) -> i64;
}

/// System clipboard text access.
pub trait Clipboard {
    /// Returns the clipboard's Unicode text, or `None` when the clipboard is unavailable, empty
    /// or holds no text.
    fn get_text(&mut self) -> Option<String>;

    /// Replaces the clipboard contents with `text`.
    fn set_text(&mut self, text: &str);
}

/// Straight-alpha RGBA8 image (row-major, top-left origin, `rgba.len() == width * height * 4`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImageData {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Pixel data, four bytes per pixel in R, G, B, A order.
    pub rgba: Vec<u8>,
}

impl ImageData {
    /// Creates an image from raw RGBA bytes, validating dimensions and length.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, PlatformError> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| PlatformError::invalid_argument("image dimensions overflow"))?;
        if width == 0 || height == 0 {
            return Err(PlatformError::invalid_argument(
                "image dimensions must be non-zero",
            ));
        }
        if rgba.len() != expected {
            return Err(PlatformError::invalid_argument(format!(
                "image buffer has {} bytes but {}x{} RGBA needs {expected}",
                rgba.len(),
                width,
                height
            )));
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }
}

/// Image encoding/decoding contract (PNG is the minimum required format).
pub trait ImageCodec {
    /// Encodes `image` (RGBA8) as a PNG file.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the image is invalid or encoding fails.
    fn encode_png(&mut self, image: &ImageData) -> Result<Vec<u8>, PlatformError>;

    /// Decodes a PNG file into RGBA8 pixels.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the bytes are not a valid PNG image or exceed the codec's
    /// size limits.
    fn decode_png(&mut self, bytes: &[u8]) -> Result<ImageData, PlatformError>;
}

/// One file-type filter for a file dialog (for example `"CSV files"` with `["*.csv"]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFilter {
    /// Human-readable filter label.
    pub name: String,
    /// Wildcard patterns such as `*.csv` or `*.txt`.
    pub patterns: Vec<String>,
}

impl FileFilter {
    /// Creates a filter from a label and wildcard patterns.
    pub fn new(name: impl Into<String>, patterns: &[&str]) -> Self {
        Self {
            name: name.into(),
            patterns: patterns
                .iter()
                .map(|pattern| (*pattern).to_owned())
                .collect(),
        }
    }
}

/// Options for open/save file dialogs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileDialogOptions {
    /// Dialog title (empty uses the system default).
    pub title: String,
    /// File-type filters in display order.
    pub filters: Vec<FileFilter>,
    /// Optional initial directory.
    pub initial_directory: Option<PathBuf>,
    /// Optional pre-filled file name for save dialogs.
    pub default_name: Option<String>,
    /// Optional default extension without a leading dot (for example `"png"`).
    pub default_extension: Option<String>,
}

impl FileDialogOptions {
    /// Creates empty dialog options with the given title.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    /// Appends a file-type filter.
    pub fn with_filter(mut self, name: impl Into<String>, patterns: &[&str]) -> Self {
        self.filters.push(FileFilter::new(name, patterns));
        self
    }
}
