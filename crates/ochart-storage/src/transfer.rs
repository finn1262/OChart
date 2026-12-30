//! Workspace export and import.
//!
//! Exports are plain, pretty-printed JSON documents at the current schema version (never the
//! internal checksummed snapshot envelope), so users can inspect, back up and move them between
//! machines. Imports accept any schema version the migration registry understands, enforce file
//! and document size caps, validate the result and optionally merge it into an existing workspace.
//!
//! # Import modes
//!
//! - [`ImportMode::Replace`]: the imported document replaces the current workspace entirely.
//! - [`ImportMode::Merge`]: the current workspace is kept intact and imported content is added.
//!   Exact duplicates (same id and same content after reference remapping) are skipped. Imported
//!   items whose id already exists with different content receive a fresh id of the form
//!   `<id>-imported`, `<id>-imported-2`, ...; study and drawing layout bindings and series
//!   dataset references are remapped to the ids chosen during the merge. Existing preferences and
//!   the existing active layout are kept; the imported active layout is adopted only when the
//!   current workspace has none.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::error::StorageError;
use crate::fsutil;
use crate::migration::document_from_value;
use crate::workspace::{
    MAX_DOCUMENT_BYTES, MAX_ID_LEN, SCHEMA_VERSION, SeriesRef, WorkspaceDocument,
    document_value_and_bytes, ensure_document_size,
};

/// Maximum size in bytes of a workspace import file (and of a pretty-printed export).
pub const MAX_IMPORT_FILE_BYTES: usize = 32 * 1024 * 1024;

/// How an imported workspace combines with the current document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImportMode {
    /// Replace the current workspace with the imported document.
    Replace,
    /// Keep the current workspace and add non-duplicate imported content under fresh ids on
    /// conflicts.
    Merge,
}

/// Serializes `document` to pretty-printed JSON bytes suitable for export and re-import.
///
/// The document must validate and its compact form must fit [`MAX_DOCUMENT_BYTES`]; the pretty
/// output (including a trailing newline) must fit [`MAX_IMPORT_FILE_BYTES`].
///
/// # Errors
///
/// Returns [`StorageError::Validation`] for invalid documents, [`StorageError::SizeLimit`] when a
/// cap is exceeded and [`StorageError::Json`] on serialization failure.
pub fn export_workspace_to_bytes(document: &WorkspaceDocument) -> Result<Vec<u8>, StorageError> {
    document.validate()?;
    let (value, compact) = document_value_and_bytes(document)?;
    ensure_document_size(compact.len(), MAX_DOCUMENT_BYTES)?;
    let mut bytes = serde_json::to_vec_pretty(&value)
        .map_err(|source| StorageError::json("workspace export", source))?;
    bytes.push(b'\n');
    if bytes.len() > MAX_IMPORT_FILE_BYTES {
        return Err(StorageError::SizeLimit {
            what: "workspace export file",
            bytes: bytes.len(),
            limit: MAX_IMPORT_FILE_BYTES,
        });
    }
    Ok(bytes)
}

/// Exports `document` to `path` atomically (temp file, `sync_all`, rename).
///
/// # Errors
///
/// Returns the errors documented on [`export_workspace_to_bytes`] plus [`StorageError::Io`].
pub fn export_workspace(
    document: &WorkspaceDocument,
    path: impl AsRef<Path>,
) -> Result<(), StorageError> {
    let bytes = export_workspace_to_bytes(document)?;
    fsutil::write_atomic(path.as_ref(), &bytes)
}

/// Imports a workspace document from JSON bytes.
///
/// The bytes are capped at [`MAX_IMPORT_FILE_BYTES`], parsed, migrated to the current schema,
/// deserialized and validated. The compact form must fit [`MAX_DOCUMENT_BYTES`].
///
/// # Errors
///
/// Returns [`StorageError::SizeLimit`], [`StorageError::Json`], [`StorageError::Migration`],
/// [`StorageError::UnsupportedSchemaVersion`] or [`StorageError::Validation`].
pub fn import_workspace_from_bytes(bytes: &[u8]) -> Result<WorkspaceDocument, StorageError> {
    if bytes.len() > MAX_IMPORT_FILE_BYTES {
        return Err(StorageError::SizeLimit {
            what: "workspace import file",
            bytes: bytes.len(),
            limit: MAX_IMPORT_FILE_BYTES,
        });
    }
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|source| StorageError::json("workspace import file", source))?;
    let document = document_from_value(value)?;
    let (_value, compact) = document_value_and_bytes(&document)?;
    ensure_document_size(compact.len(), MAX_DOCUMENT_BYTES)?;
    Ok(document)
}

/// Reads and imports a workspace document from `path`.
///
/// The file length is checked before reading so an oversized file is never loaded into memory.
///
/// # Errors
///
/// Returns the errors documented on [`import_workspace_from_bytes`] plus [`StorageError::Io`].
pub fn import_workspace(path: impl AsRef<Path>) -> Result<WorkspaceDocument, StorageError> {
    let path = path.as_ref();
    let metadata = fs::metadata(path).map_err(|source| StorageError::io(path, source))?;
    if metadata.len() > MAX_IMPORT_FILE_BYTES as u64 {
        return Err(StorageError::SizeLimit {
            what: "workspace import file",
            bytes: usize::try_from(metadata.len()).unwrap_or(usize::MAX),
            limit: MAX_IMPORT_FILE_BYTES,
        });
    }
    let bytes = fs::read(path).map_err(|source| StorageError::io(path, source))?;
    import_workspace_from_bytes(&bytes)
}

/// Applies an imported document to `current` using `mode` and returns the resulting document.
///
/// See the module documentation for the exact Replace and Merge semantics.
///
/// # Errors
///
/// Returns [`StorageError::Validation`] when either document is invalid (Merge) or the imported
/// document is invalid (Replace), and [`StorageError::SizeLimit`] is not checked here (the store
/// and exporters enforce size caps when writing).
pub fn import_into_document(
    current: &WorkspaceDocument,
    imported: &WorkspaceDocument,
    mode: ImportMode,
) -> Result<WorkspaceDocument, StorageError> {
    match mode {
        ImportMode::Replace => {
            imported.validate()?;
            Ok(imported.clone())
        }
        ImportMode::Merge => merge_documents(current, imported),
    }
}

/// Merges `imported` into `current` without modifying or removing existing content.
///
/// Both documents must be valid. The merged document is validated again before it is returned.
///
/// # Errors
///
/// Returns [`StorageError::Validation`] when an input or the merged result violates the schema.
pub fn merge_documents(
    current: &WorkspaceDocument,
    imported: &WorkspaceDocument,
) -> Result<WorkspaceDocument, StorageError> {
    current.validate()?;
    imported.validate()?;

    let mut result = current.clone();
    result.schema_version = SCHEMA_VERSION;

    // Datasets first so imported series references can be remapped to the merged dataset ids.
    let mut used_datasets: BTreeSet<String> = current
        .datasets
        .iter()
        .map(|dataset| dataset.id.clone())
        .collect();
    let mut dataset_ids: BTreeMap<String, String> = BTreeMap::new();
    for dataset in &imported.datasets {
        let exact_duplicate = current.datasets.iter().any(|existing| existing == dataset);
        match choose_merge_id(&dataset.id, exact_duplicate, &mut used_datasets) {
            Some(id) => {
                let mut copy = dataset.clone();
                copy.id = id.clone();
                result.datasets.push(copy);
                dataset_ids.insert(dataset.id.clone(), id);
            }
            None => {
                dataset_ids.insert(dataset.id.clone(), dataset.id.clone());
            }
        }
    }

    let mut used_watchlists: BTreeSet<String> = current
        .watchlists
        .iter()
        .map(|watchlist| watchlist.id.clone())
        .collect();
    for watchlist in &imported.watchlists {
        let mut mapped = watchlist.clone();
        for entry in &mut mapped.entries {
            remap_series_dataset(entry, &dataset_ids);
        }
        let exact_duplicate = current
            .watchlists
            .iter()
            .any(|existing| existing == &mapped);
        if let Some(id) = choose_merge_id(&mapped.id, exact_duplicate, &mut used_watchlists) {
            mapped.id = id;
            result.watchlists.push(mapped);
        }
    }

    let mut used_layouts: BTreeSet<String> = current
        .layouts
        .iter()
        .map(|layout| layout.id.clone())
        .collect();
    let mut layout_ids: BTreeMap<String, String> = BTreeMap::new();
    for layout in &imported.layouts {
        let mut mapped = layout.clone();
        for pane in &mut mapped.panes {
            if let Some(series) = &mut pane.series {
                remap_series_dataset(series, &dataset_ids);
            }
        }
        let original_id = mapped.id.clone();
        let exact_duplicate = current.layouts.iter().any(|existing| existing == &mapped);
        match choose_merge_id(&original_id, exact_duplicate, &mut used_layouts) {
            Some(id) => {
                mapped.id = id.clone();
                result.layouts.push(mapped);
                layout_ids.insert(original_id, id);
            }
            None => {
                layout_ids.insert(original_id.clone(), original_id);
            }
        }
    }

    let mut used_studies: BTreeSet<String> = current
        .studies
        .iter()
        .map(|study| study.id.clone())
        .collect();
    for study in &imported.studies {
        let mut mapped = study.clone();
        if let Some(layout_id) = &mut mapped.layout_id
            && let Some(merged_layout_id) = layout_ids.get(layout_id)
        {
            *layout_id = merged_layout_id.clone();
        }
        let exact_duplicate = current.studies.iter().any(|existing| existing == &mapped);
        if let Some(id) = choose_merge_id(&mapped.id, exact_duplicate, &mut used_studies) {
            mapped.id = id;
            result.studies.push(mapped);
        }
    }

    let mut used_drawings: BTreeSet<String> = current
        .drawings
        .iter()
        .map(|drawing| drawing.id.clone())
        .collect();
    for drawing in &imported.drawings {
        let mut mapped = drawing.clone();
        if let Some(layout_id) = &mut mapped.layout_id
            && let Some(merged_layout_id) = layout_ids.get(layout_id)
        {
            *layout_id = merged_layout_id.clone();
        }
        let exact_duplicate = current.drawings.iter().any(|existing| existing == &mapped);
        if let Some(id) = choose_merge_id(&mapped.id, exact_duplicate, &mut used_drawings) {
            mapped.id = id;
            result.drawings.push(mapped);
        }
    }

    let mut used_alerts: BTreeSet<String> = current
        .alerts
        .iter()
        .map(|alert| alert.id.clone())
        .collect();
    for alert in &imported.alerts {
        let mut mapped = alert.clone();
        remap_series_dataset(&mut mapped.series, &dataset_ids);
        let exact_duplicate = current.alerts.iter().any(|existing| existing == &mapped);
        if let Some(id) = choose_merge_id(&mapped.id, exact_duplicate, &mut used_alerts) {
            mapped.id = id;
            result.alerts.push(mapped);
        }
    }

    // Keep the current active layout; adopt the imported one only when the current one has none.
    if result.active_layout.is_none()
        && let Some(imported_active) = &imported.active_layout
    {
        let mapped_active = layout_ids
            .get(imported_active)
            .cloned()
            .unwrap_or_else(|| imported_active.clone());
        if result
            .layouts
            .iter()
            .any(|layout| layout.id == mapped_active)
        {
            result.active_layout = Some(mapped_active);
        }
    }

    result.validate()?;
    Ok(result)
}

/// Decides which id an imported item receives in the merged document.
///
/// Returns `None` when the item is an exact duplicate that should be skipped.
fn choose_merge_id(
    requested: &str,
    exact_duplicate: bool,
    used: &mut BTreeSet<String>,
) -> Option<String> {
    if !used.contains(requested) {
        used.insert(requested.to_owned());
        return Some(requested.to_owned());
    }
    if exact_duplicate {
        return None;
    }
    Some(unique_import_id(requested, used))
}

/// Generates a fresh, valid identifier derived from `base` and inserts it into `used`.
///
/// The loop terminates because `used` is finite and every iteration tries a distinct suffix.
fn unique_import_id(base: &str, used: &mut BTreeSet<String>) -> String {
    let mut attempt = 1u64;
    loop {
        let suffix = if attempt == 1 {
            "-imported".to_owned()
        } else {
            format!("-imported-{attempt}")
        };
        let keep = MAX_ID_LEN.saturating_sub(suffix.len());
        let mut candidate = String::new();
        if base.len() <= keep {
            candidate.push_str(base);
        } else {
            // Validated identifiers are ASCII, so byte-bounded truncation never splits a char.
            let mut length = 0usize;
            for character in base.chars() {
                if length + character.len_utf8() > keep {
                    break;
                }
                candidate.push(character);
                length += character.len_utf8();
            }
        }
        candidate.push_str(&suffix);
        if used.insert(candidate.clone()) {
            return candidate;
        }
        attempt = attempt.saturating_add(1);
    }
}

/// Remaps a series reference's optional dataset id through the merge dataset map.
fn remap_series_dataset(series: &mut SeriesRef, dataset_ids: &BTreeMap<String, String>) {
    if let Some(dataset_id) = &mut series.dataset_id
        && let Some(merged) = dataset_ids.get(dataset_id)
    {
        *dataset_id = merged.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::fs::File;

    use crate::test_support::{TempDir, sample_document};
    use crate::workspace::{
        AlertCondition, AlertRecord, DatasetRecord, Drawing, DrawingAnchor, DrawingStyle, Layout,
        Pane, SettingValue, StudyInstance, Theme, Watchlist,
    };

    #[test]
    fn export_import_roundtrip_through_bytes_and_file() {
        let document = sample_document();
        let bytes = export_workspace_to_bytes(&document).expect("export bytes");
        assert!(bytes.ends_with(b"\n"));
        let text = std::str::from_utf8(&bytes).expect("utf8 export");
        assert!(
            text.contains("\n  \"schema_version\": 1"),
            "export is pretty printed"
        );
        let imported = import_workspace_from_bytes(&bytes).expect("import bytes");
        assert_eq!(imported, document);

        let dir = TempDir::new("transfer-roundtrip");
        let path = dir.join("export.ochart.json");
        export_workspace(&document, &path).expect("export file");
        assert!(!dir.join("export.ochart.json.tmp").exists());
        let imported = import_workspace(&path).expect("import file");
        assert_eq!(imported, document);
    }

    #[test]
    fn export_rejects_invalid_documents_without_writing_files() {
        let mut document = sample_document();
        document.active_layout = Some("ghost".into());
        assert!(matches!(
            export_workspace_to_bytes(&document),
            Err(StorageError::Validation(_))
        ));
        let dir = TempDir::new("transfer-invalid");
        let path = dir.join("bad.json");
        assert!(matches!(
            export_workspace(&document, &path),
            Err(StorageError::Validation(_))
        ));
        assert!(!path.exists());
        assert!(!dir.join("bad.json.tmp").exists());
    }

    #[test]
    fn import_reports_json_migration_validation_and_size_errors() {
        assert!(matches!(
            import_workspace_from_bytes(b"not json"),
            Err(StorageError::Json { .. })
        ));
        let error = import_workspace_from_bytes(br#"{"schema_version": 5}"#)
            .expect_err("future schema version is rejected");
        assert!(matches!(
            error,
            StorageError::UnsupportedSchemaVersion {
                found: 5,
                supported: 1
            }
        ));
        let error = import_workspace_from_bytes(
            br#"{"schema_version": 1, "layouts": [{"id":"x","name":"X","panes":[]}]}"#,
        )
        .expect_err("invalid document is rejected");
        assert!(matches!(error, StorageError::Validation(_)));

        let oversized = vec![b' '; MAX_IMPORT_FILE_BYTES + 1];
        assert!(matches!(
            import_workspace_from_bytes(&oversized),
            Err(StorageError::SizeLimit {
                what: "workspace import file",
                ..
            })
        ));

        let dir = TempDir::new("transfer-missing");
        assert!(matches!(
            import_workspace(dir.join("absent.json")),
            Err(StorageError::Io { .. })
        ));
    }

    #[test]
    fn import_checks_file_size_before_reading() {
        let dir = TempDir::new("transfer-oversized-file");
        let path = dir.join("huge.json");
        let file = File::create(&path).expect("create sparse file");
        file.set_len(MAX_IMPORT_FILE_BYTES as u64 + 1)
            .expect("extend sparse file");
        drop(file);
        let error = import_workspace(&path).expect_err("oversized file is rejected");
        match error {
            StorageError::SizeLimit {
                what: "workspace import file",
                bytes,
                limit,
            } => {
                assert_eq!(bytes, MAX_IMPORT_FILE_BYTES + 1);
                assert_eq!(limit, MAX_IMPORT_FILE_BYTES);
            }
            other => panic!("unexpected error: {other}"),
        }
    }

    #[test]
    fn import_accepts_v0_exports_and_migrates_them() {
        let v0 = serde_json::json!({
            "watchlists": [{ "id": "w", "name": "W", "symbols": ["BTCUSDT"] }],
            "schema_version": 0,
            "layout": { "id": "main", "name": "Main", "symbol": "BTCUSDT", "panes": 2 }
        });
        let bytes = serde_json::to_vec_pretty(&v0).expect("v0 json");
        let imported = import_workspace_from_bytes(&bytes).expect("v0 imports");
        assert_eq!(imported.schema_version, 1);
        assert_eq!(imported.watchlists[0].entries[0].symbol, "BTCUSDT");
        assert_eq!(imported.layouts[0].panes.len(), 2);
        assert_eq!(imported.active_layout.as_deref(), Some("main"));
    }

    #[test]
    fn replace_mode_returns_the_imported_document() {
        let current = sample_document();
        let imported = WorkspaceDocument::default();
        let replaced =
            import_into_document(&current, &imported, ImportMode::Replace).expect("replace");
        assert_eq!(replaced, imported);

        let mut invalid = sample_document();
        invalid.active_layout = Some("ghost".into());
        assert!(matches!(
            import_into_document(&current, &invalid, ImportMode::Replace),
            Err(StorageError::Validation(_))
        ));
    }

    #[test]
    fn merge_keeps_current_content_and_adds_disjoint_imported_content() {
        let current = sample_document();
        let mut imported = WorkspaceDocument::default();
        imported.preferences.theme = Theme::System;
        imported.preferences.timezone = "Asia/Tokyo".into();
        imported.watchlists.push(Watchlist {
            id: "fx".into(),
            name: "FX".into(),
            entries: vec![SeriesRef {
                symbol: "EURUSD".into(),
                timeframe: "1d".into(),
                ..SeriesRef::default()
            }],
        });
        imported.datasets.push(DatasetRecord {
            id: "ds-fx".into(),
            name: "EURUSD daily".into(),
            symbol: Some("EURUSD".into()),
            timeframe: "1d".into(),
            path: "datasets/eurusd_1d.ochb".into(),
            bar_count: 10,
            imported_at_ms: 7,
            ..DatasetRecord::default()
        });
        imported.layouts.push(Layout {
            id: "grid".into(),
            name: "Grid".into(),
            active_pane: 1,
            panes: vec![
                Pane {
                    id: "left".into(),
                    title: None,
                    series: None,
                },
                Pane {
                    id: "right".into(),
                    title: Some("Right".into()),
                    series: Some(SeriesRef {
                        symbol: "EURUSD".into(),
                        timeframe: "1d".into(),
                        dataset_id: Some("ds-fx".into()),
                        ..SeriesRef::default()
                    }),
                },
            ],
        });
        imported.active_layout = Some("grid".into());
        let mut settings = BTreeMap::new();
        settings.insert("length".into(), SettingValue::Int(9));
        imported.studies.push(StudyInstance {
            id: "study-ema".into(),
            indicator_id: "ema".into(),
            layout_id: Some("grid".into()),
            pane_id: Some("right".into()),
            label: None,
            visible: true,
            settings,
        });
        imported.drawings.push(Drawing {
            id: "drawing-fib".into(),
            tool: "fib_retracement".into(),
            layout_id: Some("grid".into()),
            pane_id: Some("right".into()),
            venue: None,
            symbol: None,
            anchors: vec![
                DrawingAnchor {
                    time_ms: 1,
                    price: 1.0,
                },
                DrawingAnchor {
                    time_ms: 2,
                    price: 2.0,
                },
            ],
            style: DrawingStyle::default(),
            text: None,
            visible: true,
            locked: false,
            created_at_ms: 5,
            ..Drawing::default()
        });
        imported.alerts.push(AlertRecord {
            id: "alert-gold".into(),
            name: "Gold".into(),
            series: SeriesRef {
                symbol: "XAUUSD".into(),
                timeframe: "1h".into(),
                ..SeriesRef::default()
            },
            condition: AlertCondition::PriceCrossAbove { price: 2500.0 },
            enabled: true,
            once: false,
            note: None,
            created_at_ms: 6,
            ..AlertRecord::default()
        });

        let merged = merge_documents(&current, &imported).expect("merge disjoint content");
        merged.validate().expect("merged document is valid");

        // Current preferences, active layout and content stay untouched and first.
        assert_eq!(merged.preferences, current.preferences);
        assert_eq!(merged.active_layout, current.active_layout);
        assert_eq!(&merged.watchlists[..2], &current.watchlists[..]);
        assert_eq!(&merged.layouts[..2], &current.layouts[..]);
        assert_eq!(&merged.studies[..3], &current.studies[..]);
        assert_eq!(&merged.drawings[..2], &current.drawings[..]);
        assert_eq!(&merged.alerts[..2], &current.alerts[..]);
        assert_eq!(&merged.datasets[..1], &current.datasets[..]);

        assert_eq!(merged.watchlists.len(), 3);
        assert_eq!(merged.watchlists[2].id, "fx");
        assert_eq!(merged.datasets.len(), 2);
        assert_eq!(merged.datasets[1].id, "ds-fx");
        assert_eq!(merged.layouts.len(), 3);
        assert_eq!(merged.layouts[2].id, "grid");
        assert_eq!(
            merged.layouts[2].panes[1]
                .series
                .as_ref()
                .and_then(|s| s.dataset_id.as_deref()),
            Some("ds-fx")
        );
        assert_eq!(merged.studies.len(), 4);
        assert_eq!(merged.studies[3].id, "study-ema");
        assert_eq!(merged.studies[3].layout_id.as_deref(), Some("grid"));
        assert_eq!(merged.drawings.len(), 3);
        assert_eq!(merged.drawings[2].id, "drawing-fib");
        assert_eq!(merged.drawings[2].layout_id.as_deref(), Some("grid"));
        assert_eq!(merged.alerts.len(), 3);
        assert_eq!(merged.alerts[2].id, "alert-gold");
        assert_eq!(merged.alerts[2].series.symbol, "XAUUSD");

        // Inputs are never mutated.
        assert_eq!(current, sample_document());
    }

    #[test]
    fn merge_renames_conflicting_ids_and_remaps_bindings_and_dataset_references() {
        let current = sample_document();
        let mut imported = sample_document();
        imported.datasets[0].bar_count = 20_000;
        imported.watchlists[1].name = "Alts Imported".into();
        imported.layouts[0].name = "Main Imported".into();

        let merged = merge_documents(&current, &imported).expect("merge conflicts");
        merged.validate().expect("merged document is valid");

        // Existing content stays first and untouched.
        assert_eq!(&merged.datasets[..1], &current.datasets[..]);
        assert_eq!(&merged.watchlists[..2], &current.watchlists[..]);
        assert_eq!(&merged.layouts[..2], &current.layouts[..]);
        assert_eq!(&merged.studies[..3], &current.studies[..]);
        assert_eq!(&merged.drawings[..2], &current.drawings[..]);
        assert_eq!(merged.alerts, current.alerts);

        // Conflicting dataset receives a fresh id; every imported reference follows it.
        assert_eq!(merged.datasets.len(), 2);
        assert_eq!(merged.datasets[1].id, "ds-sol-imported");
        assert_eq!(merged.datasets[1].bar_count, 20_000);

        // majors is an exact duplicate and is skipped; alts conflicts and is renamed.
        assert_eq!(merged.watchlists.len(), 3);
        assert_eq!(merged.watchlists[2].id, "alts-imported");
        assert_eq!(merged.watchlists[2].name, "Alts Imported");
        assert_eq!(
            merged.watchlists[2].entries[0].dataset_id.as_deref(),
            Some("ds-sol-imported")
        );

        // main conflicts (renamed); scalp differs only through its remapped dataset reference.
        assert_eq!(merged.layouts.len(), 4);
        assert_eq!(merged.layouts[2].id, "main-imported");
        assert_eq!(merged.layouts[2].name, "Main Imported");
        assert_eq!(merged.layouts[3].id, "scalp-imported");
        assert_eq!(
            merged.layouts[3].panes[0]
                .series
                .as_ref()
                .and_then(|series| series.dataset_id.as_deref()),
            Some("ds-sol-imported")
        );

        // study-macd (no layout binding) is an exact duplicate; the bound studies follow main.
        assert_eq!(merged.studies.len(), 5);
        let added_studies = &merged.studies[3..];
        assert_eq!(added_studies[0].id, "study-sma-imported");
        assert_eq!(added_studies[0].layout_id.as_deref(), Some("main-imported"));
        assert_eq!(added_studies[0].pane_id.as_deref(), Some("price"));
        assert_eq!(added_studies[1].id, "study-rsi-imported");
        assert_eq!(added_studies[1].layout_id.as_deref(), Some("main-imported"));
        assert_eq!(added_studies[1].pane_id, None);

        // The bound trend drawing follows main; the unbound horizontal drawing is a duplicate.
        assert_eq!(merged.drawings.len(), 3);
        assert_eq!(merged.drawings[2].id, "drawing-trend-imported");
        assert_eq!(
            merged.drawings[2].layout_id.as_deref(),
            Some("main-imported")
        );
        assert_eq!(merged.drawings[2].pane_id.as_deref(), Some("price"));

        // Current active layout remains selected.
        assert_eq!(merged.active_layout.as_deref(), Some("main"));
    }

    #[test]
    fn merge_adopts_imported_active_layout_when_current_has_none() {
        let mut current = sample_document();
        current.active_layout = None;
        let mut imported = sample_document();
        imported.layouts[0].name = "Main Imported".into();

        let merged = merge_documents(&current, &imported).expect("merge");
        merged.validate().expect("merged document is valid");
        assert_eq!(merged.active_layout.as_deref(), Some("main-imported"));
        assert!(
            merged
                .layouts
                .iter()
                .any(|layout| layout.id == "main-imported")
        );

        // When the current active layout exists it is never replaced by the imported one.
        let mut current = sample_document();
        current.active_layout = Some("scalp".into());
        let merged = merge_documents(&current, &sample_document()).expect("merge identical");
        assert_eq!(merged.active_layout.as_deref(), Some("scalp"));
        assert_eq!(
            merged, current,
            "merging an identical workspace changes nothing"
        );
    }

    #[test]
    fn merge_generates_valid_fresh_ids_for_long_and_repeated_conflicts() {
        let long_id = "a".repeat(MAX_ID_LEN);
        let mut current = WorkspaceDocument::default();
        current.watchlists.push(Watchlist {
            id: long_id.clone(),
            name: "Current long".into(),
            entries: Vec::new(),
        });
        current.watchlists.push(Watchlist {
            id: "dup".into(),
            name: "Dup".into(),
            entries: Vec::new(),
        });
        current.watchlists.push(Watchlist {
            id: "dup-imported".into(),
            name: "Dup imported".into(),
            entries: Vec::new(),
        });

        let mut imported = WorkspaceDocument::default();
        imported.watchlists.push(Watchlist {
            id: long_id,
            name: "Imported long".into(),
            entries: Vec::new(),
        });
        imported.watchlists.push(Watchlist {
            id: "dup".into(),
            name: "Other dup".into(),
            entries: Vec::new(),
        });

        let merged = merge_documents(&current, &imported).expect("merge repeated conflicts");
        merged.validate().expect("merged document is valid");
        assert_eq!(merged.watchlists.len(), 5);

        let long_merged = &merged.watchlists[3];
        assert_eq!(long_merged.id.len(), MAX_ID_LEN);
        assert!(long_merged.id.ends_with("-imported"));
        assert_eq!(long_merged.name, "Imported long");

        assert_eq!(merged.watchlists[4].id, "dup-imported-2");
        assert_eq!(merged.watchlists[4].name, "Other dup");
    }

    #[test]
    fn merge_rejects_invalid_inputs() {
        let valid = sample_document();
        let mut invalid = sample_document();
        invalid.datasets[0].path = "../escape.ochb".into();
        assert!(matches!(
            merge_documents(&invalid, &valid),
            Err(StorageError::Validation(_))
        ));
        assert!(matches!(
            merge_documents(&valid, &invalid),
            Err(StorageError::Validation(_))
        ));
    }
}
