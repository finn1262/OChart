//! Local dataset storage: an `.ochb` bar file plus a JSON metadata sidecar.
//!
//! [`save_imported_dataset`] writes `<name>.ochb` and `<name>.meta.json` into a directory using
//! temporary files and atomic renames so a crash never leaves a half-written dataset under the
//! final names. Dataset names are restricted to safe file stems: ASCII letters, digits, `_`,
//! `-` and `.` (not leading or trailing), at most 64 bytes, and never a reserved Windows device
//! name. This keeps untrusted user-supplied names from escaping the dataset directory.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ochart_core::{ClosedBar, Time};
use serde_json::Value;

use crate::normalize::normalize_closed_bars;
use crate::ochb::{OCHB_FORMAT_VERSION, OchbError, read_ochb, write_ochb};

/// Schema version of the dataset metadata sidecar written by this crate.
pub const DATASET_SCHEMA_VERSION: u32 = 1;

const MAX_DATASET_NAME_BYTES: usize = 64;
const RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Metadata sidecar stored next to an `.ochb` dataset file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatasetMetadata {
    /// Metadata schema version; currently [`DATASET_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Dataset name (the file stem shared by the `.ochb` file and the metadata sidecar).
    pub name: String,
    /// Bar file format identifier; always `"ochb"`.
    pub format: String,
    /// Bar file format version; currently [`OCHB_FORMAT_VERSION`].
    pub format_version: u16,
    /// Number of closed bars stored in the bar file.
    pub bar_count: usize,
    /// Open time of the first bar, or `None` for an empty dataset.
    pub first_time: Option<Time>,
    /// Open time of the last bar, or `None` for an empty dataset.
    pub last_time: Option<Time>,
}

/// Result of saving a dataset: file locations and the metadata that was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedDataset {
    /// Path of the written `.ochb` bar file.
    pub ochb_path: PathBuf,
    /// Path of the written `.meta.json` metadata sidecar.
    pub metadata_path: PathBuf,
    /// Metadata written to the sidecar.
    pub metadata: DatasetMetadata,
}

/// Error produced while saving or loading a dataset.
#[derive(Debug)]
pub enum DatasetError {
    /// The dataset name is not a safe file stem.
    InvalidName,
    /// Underlying file system error.
    Io(io::Error),
    /// The bar file failed `.ochb` validation.
    Ochb(OchbError),
    /// The metadata sidecar is not valid JSON for [`DatasetMetadata`].
    Metadata(serde_json::Error),
    /// The metadata sidecar declares a schema version this implementation does not understand.
    UnsupportedSchema {
        /// Schema version found in the sidecar.
        found: u32,
    },
    /// The metadata sidecar is inconsistent with the dataset name or format.
    CorruptMetadata(String),
    /// The bar file row count or time range disagrees with the metadata sidecar.
    BarCountMismatch {
        /// Bar count declared by the metadata sidecar.
        metadata: usize,
        /// Bar count actually read from the bar file.
        file: usize,
    },
}

impl fmt::Display for DatasetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName => formatter.write_str(
                "dataset name must be 1-64 characters of ASCII letters, digits, '_', '-' or '.', starting and ending with a letter or digit",
            ),
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::Ochb(error) => write!(formatter, "bar file error: {error}"),
            Self::Metadata(error) => write!(formatter, "invalid dataset metadata: {error}"),
            Self::UnsupportedSchema { found } => write!(
                formatter,
                "unsupported dataset metadata schema version {found}; expected {DATASET_SCHEMA_VERSION}"
            ),
            Self::CorruptMetadata(message) => {
                write!(formatter, "inconsistent dataset metadata: {message}")
            }
            Self::BarCountMismatch { metadata, file } => write!(
                formatter,
                "dataset metadata declares {metadata} bars but the bar file holds {file}"
            ),
        }
    }
}

impl std::error::Error for DatasetError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Ochb(error) => Some(error),
            Self::Metadata(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for DatasetError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<OchbError> for DatasetError {
    fn from(error: OchbError) -> Self {
        Self::Ochb(error)
    }
}

impl From<serde_json::Error> for DatasetError {
    fn from(error: serde_json::Error) -> Self {
        Self::Metadata(error)
    }
}

/// Validates a dataset name as a safe file stem.
///
/// # Errors
///
/// Returns [`DatasetError::InvalidName`] when the name is empty, longer than 64 bytes, contains
/// characters outside ASCII letters, digits, `_`, `-` and `.`, starts or ends with a non
/// alphanumeric character, or starts with a reserved Windows device name. The device check
/// covers the component before the first dot, because Windows maps names such as `CON.x`,
/// `NUL.1m` or `COM1.btc` (and therefore `CON.x.ochb`) to the device regardless of directory
/// or extension.
pub fn validate_dataset_name(name: &str) -> Result<(), DatasetError> {
    if name.is_empty() || name.len() > MAX_DATASET_NAME_BYTES {
        return Err(DatasetError::InvalidName);
    }
    let bytes = name.as_bytes();
    let Some(&first) = bytes.first() else {
        return Err(DatasetError::InvalidName);
    };
    let Some(&last) = bytes.last() else {
        return Err(DatasetError::InvalidName);
    };
    if !first.is_ascii_alphanumeric() || !last.is_ascii_alphanumeric() {
        return Err(DatasetError::InvalidName);
    }
    if !bytes
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return Err(DatasetError::InvalidName);
    }
    // Windows resolves "<device>.<anything>" to the device regardless of directory or extension,
    // so the component before the first dot is what must not be a reserved device name.
    let device_component = name.split('.').next().unwrap_or(name);
    if RESERVED_NAMES
        .iter()
        .any(|reserved| device_component.eq_ignore_ascii_case(reserved))
    {
        return Err(DatasetError::InvalidName);
    }
    Ok(())
}

/// Path of the `.ochb` bar file for dataset `name` inside `dir`.
pub fn ochb_dataset_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.ochb"))
}

/// Path of the `.meta.json` sidecar for dataset `name` inside `dir`.
pub fn metadata_dataset_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.meta.json"))
}

/// Saves `bars` as an imported dataset named `name` inside `dir`.
///
/// The bars are normalized first (sorted by open time, duplicate timestamps keep the latest
/// occurrence). The directory is created when missing. `<name>.ochb` and `<name>.meta.json` are
/// written through temporary files and atomically renamed over any previous dataset of the same
/// name; the bar file is replaced before the metadata sidecar.
///
/// # Errors
///
/// Returns [`DatasetError::InvalidName`] for an unsafe name, [`DatasetError::Ochb`] when the
/// bar file cannot be written, and [`DatasetError::Io`] for directory or rename failures.
pub fn save_imported_dataset(
    dir: &Path,
    name: &str,
    bars: &[ClosedBar],
) -> Result<SavedDataset, DatasetError> {
    validate_dataset_name(name)?;
    let normalized = normalize_closed_bars(bars.iter().copied());
    let normalized_bars = normalized.bars();
    let metadata = DatasetMetadata {
        schema_version: DATASET_SCHEMA_VERSION,
        name: name.to_owned(),
        format: "ochb".to_owned(),
        format_version: OCHB_FORMAT_VERSION,
        bar_count: normalized_bars.len(),
        first_time: normalized_bars.first().map(ClosedBar::time),
        last_time: normalized_bars.last().map(ClosedBar::time),
    };
    let metadata_bytes = serde_json::to_vec_pretty(&metadata_to_value(&metadata))?;
    fs::create_dir_all(dir)?;

    let ochb_path = ochb_dataset_path(dir, name);
    let metadata_path = metadata_dataset_path(dir, name);
    let temp_ochb = dir.join(format!("{name}.ochb.tmp"));
    let temp_metadata = dir.join(format!("{name}.meta.json.tmp"));

    let result = (|| -> Result<(), DatasetError> {
        write_ochb(&temp_ochb, normalized_bars)?;
        fs::write(&temp_metadata, &metadata_bytes)?;
        fs::rename(&temp_ochb, &ochb_path)?;
        fs::rename(&temp_metadata, &metadata_path)?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temp_ochb);
        let _ = fs::remove_file(&temp_metadata);
        return Err(error);
    }
    Ok(SavedDataset {
        ochb_path,
        metadata_path,
        metadata,
    })
}

/// Reads and validates the metadata sidecar for dataset `name` inside `dir`.
///
/// # Errors
///
/// Returns [`DatasetError::InvalidName`] for an unsafe name, [`DatasetError::Io`] when the
/// sidecar cannot be read, [`DatasetError::Metadata`] when it is not valid metadata JSON,
/// [`DatasetError::UnsupportedSchema`] for an unknown schema version and
/// [`DatasetError::CorruptMetadata`] when the name or format fields are inconsistent.
pub fn read_dataset_metadata(dir: &Path, name: &str) -> Result<DatasetMetadata, DatasetError> {
    validate_dataset_name(name)?;
    let bytes = fs::read(metadata_dataset_path(dir, name))?;
    let value: Value = serde_json::from_slice(&bytes)?;
    let metadata = metadata_from_value(&value)?;
    if metadata.schema_version != DATASET_SCHEMA_VERSION {
        return Err(DatasetError::UnsupportedSchema {
            found: metadata.schema_version,
        });
    }
    if metadata.name != name {
        return Err(DatasetError::CorruptMetadata(format!(
            "metadata names dataset '{}' instead of '{name}'",
            metadata.name
        )));
    }
    if metadata.format != "ochb" || metadata.format_version != OCHB_FORMAT_VERSION {
        return Err(DatasetError::CorruptMetadata(format!(
            "unsupported bar format '{}' version {}",
            metadata.format, metadata.format_version
        )));
    }
    Ok(metadata)
}

/// Loads a saved dataset: validates its metadata sidecar, reads the `.ochb` bar file and checks
/// that the bar count and time range match the metadata.
///
/// # Errors
///
/// Returns a [`DatasetError`] when the name is unsafe, either file is missing or corrupt, or the
/// bar file disagrees with its metadata.
pub fn load_dataset(dir: &Path, name: &str) -> Result<Vec<ClosedBar>, DatasetError> {
    let metadata = read_dataset_metadata(dir, name)?;
    let bars = read_ochb(&ochb_dataset_path(dir, name))?;
    if bars.len() != metadata.bar_count {
        return Err(DatasetError::BarCountMismatch {
            metadata: metadata.bar_count,
            file: bars.len(),
        });
    }
    let first_time = bars.first().map(ClosedBar::time);
    let last_time = bars.last().map(ClosedBar::time);
    if first_time != metadata.first_time || last_time != metadata.last_time {
        return Err(DatasetError::CorruptMetadata(
            "bar time range disagrees with the metadata sidecar".to_owned(),
        ));
    }
    Ok(bars)
}

fn metadata_to_value(metadata: &DatasetMetadata) -> Value {
    serde_json::json!({
        "schema_version": metadata.schema_version,
        "name": metadata.name,
        "format": metadata.format,
        "format_version": metadata.format_version,
        "bar_count": metadata.bar_count,
        "first_time": metadata.first_time,
        "last_time": metadata.last_time,
    })
}

fn metadata_from_value(value: &Value) -> Result<DatasetMetadata, DatasetError> {
    let Some(object) = value.as_object() else {
        return Err(DatasetError::CorruptMetadata(
            "metadata must be a JSON object".to_owned(),
        ));
    };
    let corrupt = |message: &str| DatasetError::CorruptMetadata(message.to_owned());
    let schema_version = object
        .get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| corrupt("schema_version must be an unsigned 32-bit integer"))?;
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| corrupt("name must be a string"))?
        .to_owned();
    let format = object
        .get("format")
        .and_then(Value::as_str)
        .ok_or_else(|| corrupt("format must be a string"))?
        .to_owned();
    let format_version = object
        .get("format_version")
        .and_then(Value::as_u64)
        .and_then(|value| u16::try_from(value).ok())
        .ok_or_else(|| corrupt("format_version must be an unsigned 16-bit integer"))?;
    let bar_count = object
        .get("bar_count")
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| corrupt("bar_count must be an unsigned integer"))?;
    let first_time = optional_time(object.get("first_time"))
        .map_err(|()| corrupt("first_time must be an integer or null"))?;
    let last_time = optional_time(object.get("last_time"))
        .map_err(|()| corrupt("last_time must be an integer or null"))?;
    Ok(DatasetMetadata {
        schema_version,
        name,
        format,
        format_version,
        bar_count,
        first_time,
        last_time,
    })
}

fn optional_time(value: Option<&Value>) -> Result<Option<Time>, ()> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value.as_i64().map(Some).ok_or(()),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("ochart-dataset-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn bars(count: i64) -> Vec<ClosedBar> {
        (0..count)
            .map(|index| {
                ClosedBar::new(index * 60_000, 10.0, 11.0, 9.0, 10.5, 1.0 + index as f64)
                    .expect("valid bar")
            })
            .collect()
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = TempDir::new("roundtrip");
        let input = bars(25);
        let saved = save_imported_dataset(dir.path(), "btc-1m", &input).expect("save");
        assert_eq!(saved.metadata.bar_count, 25);
        assert_eq!(saved.metadata.first_time, Some(0));
        assert_eq!(saved.metadata.last_time, Some(24 * 60_000));
        assert_eq!(saved.metadata.schema_version, DATASET_SCHEMA_VERSION);
        assert!(saved.ochb_path.exists());
        assert!(saved.metadata_path.exists());
        assert_eq!(
            saved.ochb_path.file_name().and_then(|name| name.to_str()),
            Some("btc-1m.ochb")
        );
        assert_eq!(
            saved
                .metadata_path
                .file_name()
                .and_then(|name| name.to_str()),
            Some("btc-1m.meta.json")
        );

        let metadata = read_dataset_metadata(dir.path(), "btc-1m").expect("metadata");
        assert_eq!(metadata, saved.metadata);
        let loaded = load_dataset(dir.path(), "btc-1m").expect("load");
        assert_eq!(loaded, input);
        // Temporary files were renamed away.
        assert!(!dir.path().join("btc-1m.ochb.tmp").exists());
        assert!(!dir.path().join("btc-1m.meta.json.tmp").exists());
    }

    #[test]
    fn save_normalizes_bars_and_reports_normalized_metadata() {
        let dir = TempDir::new("normalize");
        let mut input = bars(3);
        input.push(bars(1)[0]);
        input.reverse();
        let saved = save_imported_dataset(dir.path(), "normalized", &input).expect("save");
        assert_eq!(saved.metadata.bar_count, 3);
        let loaded = load_dataset(dir.path(), "normalized").expect("load");
        assert_eq!(loaded, bars(3));
    }

    #[test]
    fn empty_dataset_round_trips() {
        let dir = TempDir::new("empty");
        let saved = save_imported_dataset(dir.path(), "empty", &[]).expect("save");
        assert_eq!(saved.metadata.bar_count, 0);
        assert_eq!(saved.metadata.first_time, None);
        assert_eq!(saved.metadata.last_time, None);
        assert!(load_dataset(dir.path(), "empty").expect("load").is_empty());
    }

    #[test]
    fn saving_again_replaces_the_previous_dataset() {
        let dir = TempDir::new("replace");
        save_imported_dataset(dir.path(), "data", &bars(5)).expect("first save");
        save_imported_dataset(dir.path(), "data", &bars(9)).expect("second save");
        assert_eq!(load_dataset(dir.path(), "data").expect("load").len(), 9);
        let metadata = read_dataset_metadata(dir.path(), "data").expect("metadata");
        assert_eq!(metadata.bar_count, 9);
    }

    #[test]
    fn unsafe_dataset_names_are_rejected() {
        for name in [
            "",
            " ",
            "../escape",
            "a/b",
            "a\\b",
            ".hidden",
            "trailing.",
            "has space",
            "colon:name",
            "CON",
            "nul",
            "Com1",
            "LPT9",
            "semi;colon",
            "unicode-\u{00e9}",
        ] {
            assert!(
                matches!(validate_dataset_name(name), Err(DatasetError::InvalidName)),
                "expected invalid name: {name:?}"
            );
            let dir = TempDir::new("invalid-name");
            assert!(matches!(
                save_imported_dataset(dir.path(), name, &[]),
                Err(DatasetError::InvalidName)
            ));
        }
        let long = "a".repeat(65);
        assert!(matches!(
            validate_dataset_name(&long),
            Err(DatasetError::InvalidName)
        ));
        for name in [
            "a",
            "A1",
            "btc-usd.1m",
            "x_y-z",
            "conx",
            "a.con",
            "com1x",
            "console.data",
            "null.data",
            "lpt10.data",
            &"a".repeat(64),
        ] {
            assert!(
                validate_dataset_name(name).is_ok(),
                "expected valid: {name}"
            );
        }
    }

    #[test]
    fn reserved_device_names_are_rejected_with_any_suffix_or_extension() {
        // Windows maps "<device>.<anything>" to the device, so these would resolve to CON, NUL,
        // COM1, ... instead of files inside the dataset directory.
        for name in [
            "CON.x",
            "con.anything",
            "nul.data",
            "NUL.1m",
            "COM1.1m",
            "com1.btc",
            "COM9.x.y",
            "LPT1.a.b",
            "lpt9.1m",
            "PRN.x",
            "aux.1m",
            "AUX.data",
        ] {
            assert!(
                matches!(validate_dataset_name(name), Err(DatasetError::InvalidName)),
                "expected invalid reserved device name: {name:?}"
            );
            let dir = TempDir::new("reserved-device");
            assert!(matches!(
                save_imported_dataset(dir.path(), name, &[]),
                Err(DatasetError::InvalidName)
            ));
            assert!(matches!(
                read_dataset_metadata(dir.path(), name),
                Err(DatasetError::InvalidName)
            ));
            assert!(matches!(
                load_dataset(dir.path(), name),
                Err(DatasetError::InvalidName)
            ));
        }
    }

    #[test]
    fn corrupt_or_mismatched_metadata_is_detected() {
        let dir = TempDir::new("corrupt-meta");
        save_imported_dataset(dir.path(), "data", &bars(4)).expect("save");
        let metadata_path = metadata_dataset_path(dir.path(), "data");

        // Invalid JSON.
        fs::write(&metadata_path, b"{ not json").expect("write");
        assert!(matches!(
            load_dataset(dir.path(), "data"),
            Err(DatasetError::Metadata(_))
        ));

        // Unsupported schema version.
        let mut metadata =
            read_dataset_metadata_after_restore(dir.path(), &metadata_path, &bars(4));
        metadata.schema_version = 99;
        fs::write(
            &metadata_path,
            serde_json::to_vec(&metadata_to_value(&metadata)).expect("json"),
        )
        .expect("write");
        assert!(matches!(
            read_dataset_metadata(dir.path(), "data"),
            Err(DatasetError::UnsupportedSchema { found: 99 })
        ));

        // Bar count mismatch.
        let mut metadata =
            read_dataset_metadata_after_restore(dir.path(), &metadata_path, &bars(4));
        metadata.bar_count = 10;
        fs::write(
            &metadata_path,
            serde_json::to_vec(&metadata_to_value(&metadata)).expect("json"),
        )
        .expect("write");
        assert!(matches!(
            load_dataset(dir.path(), "data"),
            Err(DatasetError::BarCountMismatch {
                metadata: 10,
                file: 4
            })
        ));

        // Name mismatch.
        let mut metadata =
            read_dataset_metadata_after_restore(dir.path(), &metadata_path, &bars(4));
        metadata.name = "other".to_owned();
        fs::write(
            &metadata_path,
            serde_json::to_vec(&metadata_to_value(&metadata)).expect("json"),
        )
        .expect("write");
        assert!(matches!(
            read_dataset_metadata(dir.path(), "data"),
            Err(DatasetError::CorruptMetadata(_))
        ));
    }

    fn read_dataset_metadata_after_restore(
        dir: &Path,
        metadata_path: &Path,
        bars: &[ClosedBar],
    ) -> DatasetMetadata {
        let _ = fs::remove_file(metadata_path);
        save_imported_dataset(dir, "data", bars).expect("save");
        let bytes = fs::read(metadata_path).expect("read metadata");
        let value: Value = serde_json::from_slice(&bytes).expect("metadata json");
        metadata_from_value(&value).expect("metadata fields")
    }

    #[test]
    fn missing_files_report_errors() {
        let dir = TempDir::new("missing");
        assert!(matches!(
            read_dataset_metadata(dir.path(), "absent"),
            Err(DatasetError::Io(_))
        ));
        assert!(matches!(
            load_dataset(dir.path(), "absent"),
            Err(DatasetError::Io(_))
        ));
    }

    #[test]
    fn corrupt_bar_file_is_detected_through_load_dataset() {
        let dir = TempDir::new("corrupt-bars");
        save_imported_dataset(dir.path(), "data", &bars(4)).expect("save");
        let ochb_path = ochb_dataset_path(dir.path(), "data");
        let mut bytes = fs::read(&ochb_path).expect("read");
        let last = bytes.len() - 20;
        bytes[last] ^= 0xFF;
        fs::write(&ochb_path, &bytes).expect("write");
        assert!(matches!(
            load_dataset(dir.path(), "data"),
            Err(DatasetError::Ochb(_))
        ));
    }
}
