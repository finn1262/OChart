//! Schema migration framework and the built-in v0 draft to v1 workspace migration.
//!
//! Workspace files are versioned by their `schema_version` field. Loading a workspace never
//! deserializes straight into the current structs: it first reads the JSON value, detects the
//! schema version (a missing or `null` version means the legacy v0 draft), walks a contiguous
//! chain of registered forward migrations and only then deserializes and validates the current
//! schema. Files from a newer schema version are rejected explicitly and never quarantined.
//!
//! The framework is intentionally tiny: a migration is a pure function from one JSON object to
//! the next version. The registry validates that registered steps advance exactly one version and
//! that the chain has no gaps.

use serde_json::{Map, Value};

use crate::error::StorageError;
use crate::workspace::{
    Layout, MAX_PANES_PER_LAYOUT, Pane, SCHEMA_VERSION, SeriesRef, WorkspaceDocument,
};

/// Signature of a forward migration step. It receives the document as JSON and returns the
/// transformed document of the next schema version, or a human-readable failure reason.
pub type MigrationFn = fn(Value) -> Result<Value, String>;

/// Errors produced by schema detection and migration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MigrationError {
    /// The `schema_version` field is not a non-negative integer, or the document root is not an
    /// object.
    InvalidSchemaVersion {
        /// Why the version could not be determined.
        reason: String,
    },
    /// The document declares a schema version newer than the registry supports.
    UnsupportedVersion {
        /// Version found in the document.
        found: u32,
        /// Newest version the registry can migrate to.
        supported: u32,
    },
    /// No migration is registered for some intermediate version in the chain.
    MissingStep {
        /// Version from which no step exists.
        from: u32,
    },
    /// A migration could not be registered (duplicate source version or a jump larger than one).
    InvalidRegistration {
        /// Why the registration was rejected.
        reason: String,
    },
    /// A registered migration step failed.
    StepFailed {
        /// Source version of the failing step.
        from: u32,
        /// Target version of the failing step.
        to: u32,
        /// Failure reason returned by the step.
        reason: String,
    },
}

impl std::fmt::Display for MigrationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSchemaVersion { reason } => {
                write!(formatter, "invalid schema_version: {reason}")
            }
            Self::UnsupportedVersion { found, supported } => write!(
                formatter,
                "document schema version {found} is newer than supported version {supported}"
            ),
            Self::MissingStep { from } => {
                write!(
                    formatter,
                    "no migration registered from schema version {from}"
                )
            }
            Self::InvalidRegistration { reason } => {
                write!(formatter, "invalid migration registration: {reason}")
            }
            Self::StepFailed { from, to, reason } => {
                write!(formatter, "migration {from} -> {to} failed: {reason}")
            }
        }
    }
}

impl std::error::Error for MigrationError {}

/// One registered forward migration step.
#[derive(Clone, Debug)]
pub struct Migration {
    from: u32,
    to: u32,
    description: &'static str,
    apply: MigrationFn,
}

impl Migration {
    /// Creates a migration step from version `from` to `from + 1`.
    #[must_use]
    pub fn new(from: u32, to: u32, description: &'static str, apply: MigrationFn) -> Self {
        Self {
            from,
            to,
            description,
            apply,
        }
    }

    /// Schema version this step reads.
    #[must_use]
    pub fn from_version(&self) -> u32 {
        self.from
    }

    /// Schema version this step produces.
    #[must_use]
    pub fn to_version(&self) -> u32 {
        self.to
    }

    /// Short human-readable description of the step.
    #[must_use]
    pub fn description(&self) -> &'static str {
        self.description
    }
}

/// An ordered set of forward migrations.
///
/// Build the default registry with [`MigrationRegistry::builtin`] (it contains the v0 -> v1
/// migration). [`MigrationRegistry::new`] starts empty for tests and future tooling.
#[derive(Clone, Debug, Default)]
pub struct MigrationRegistry {
    steps: Vec<Migration>,
}

impl MigrationRegistry {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates the registry containing every built-in migration (currently v0 -> v1).
    #[must_use]
    pub fn builtin() -> Self {
        Self {
            steps: vec![Migration::new(
                0,
                1,
                "v0 draft workspace (bare watchlist symbols, singular layout) to schema v1",
                migrate_v0_to_v1,
            )],
        }
    }

    /// Registers an additional migration step.
    ///
    /// # Errors
    ///
    /// Returns [`MigrationError::InvalidRegistration`] when the step does not advance exactly one
    /// version or when a step from the same source version is already registered.
    pub fn register(&mut self, step: Migration) -> Result<(), MigrationError> {
        if step.to != step.from.saturating_add(1) {
            return Err(MigrationError::InvalidRegistration {
                reason: format!(
                    "migration must advance exactly one version, got {} -> {}",
                    step.from, step.to
                ),
            });
        }
        if self.steps.iter().any(|existing| existing.from == step.from) {
            return Err(MigrationError::InvalidRegistration {
                reason: format!(
                    "a migration from version {} is already registered",
                    step.from
                ),
            });
        }
        self.steps.push(step);
        Ok(())
    }

    /// Returns the registered steps in registration order.
    #[must_use]
    pub fn migrations(&self) -> &[Migration] {
        &self.steps
    }

    /// Newest schema version reachable through this registry (0 for an empty registry).
    #[must_use]
    pub fn latest_version(&self) -> u32 {
        self.steps
            .iter()
            .map(Migration::to_version)
            .max()
            .unwrap_or(0)
    }

    /// Migrates `value` from its detected schema version to [`Self::latest_version`].
    ///
    /// The returned value always carries the target `schema_version` field.
    ///
    /// # Errors
    ///
    /// - [`MigrationError::InvalidSchemaVersion`] when the root is not an object or
    ///   `schema_version` is not a non-negative integer;
    /// - [`MigrationError::UnsupportedVersion`] when the document is newer than the registry;
    /// - [`MigrationError::MissingStep`] when the chain has a gap;
    /// - [`MigrationError::StepFailed`] when a step function fails.
    pub fn migrate(&self, mut value: Value) -> Result<Value, MigrationError> {
        let start = detect_schema_version(&value)?;
        let latest = self.latest_version();
        if start > latest {
            return Err(MigrationError::UnsupportedVersion {
                found: start,
                supported: latest,
            });
        }
        let mut current = start;
        while current < latest {
            let step = self
                .steps
                .iter()
                .find(|step| step.from_version() == current)
                .ok_or(MigrationError::MissingStep { from: current })?;
            let target = step.to_version();
            let applied = (step.apply)(value).map_err(|reason| MigrationError::StepFailed {
                from: current,
                to: target,
                reason,
            })?;
            let Value::Object(mut object) = applied else {
                return Err(MigrationError::StepFailed {
                    from: current,
                    to: target,
                    reason: "migration step did not return a JSON object".to_owned(),
                });
            };
            object.insert("schema_version".into(), Value::from(target));
            value = Value::Object(object);
            current = target;
        }
        Ok(value)
    }
}

/// Determines the schema version of a workspace JSON value.
///
/// A missing or `null` `schema_version` is the legacy v0 draft. Any other value must be a
/// non-negative integer that fits in `u32`.
///
/// # Errors
///
/// Returns [`MigrationError::InvalidSchemaVersion`] when the root is not an object or the field
/// has an invalid type or value.
pub fn detect_schema_version(value: &Value) -> Result<u32, MigrationError> {
    let Some(object) = value.as_object() else {
        return Err(MigrationError::InvalidSchemaVersion {
            reason: "workspace document must be a JSON object".to_owned(),
        });
    };
    match object.get("schema_version") {
        None | Some(Value::Null) => Ok(0),
        Some(Value::Number(number)) => match number.as_u64() {
            Some(version) => {
                u32::try_from(version).map_err(|_| MigrationError::InvalidSchemaVersion {
                    reason: format!("schema_version {version} is out of range"),
                })
            }
            None => Err(MigrationError::InvalidSchemaVersion {
                reason: format!("schema_version must be a non-negative integer, found {number}"),
            }),
        },
        Some(other) => Err(MigrationError::InvalidSchemaVersion {
            reason: format!("schema_version must be a non-negative integer, found {other}"),
        }),
    }
}

/// Migrates a JSON value with the built-in registry, deserializes it and validates the result.
///
/// # Errors
///
/// Returns [`StorageError::UnsupportedSchemaVersion`] for documents newer than this build,
/// [`StorageError::Migration`] for migration failures, [`StorageError::Json`] for malformed
/// documents and [`StorageError::Validation`] when schema rules are violated.
pub fn document_from_value(value: Value) -> Result<WorkspaceDocument, StorageError> {
    let registry = MigrationRegistry::builtin();
    debug_assert_eq!(registry.latest_version(), SCHEMA_VERSION);
    let migrated = registry.migrate(value).map_err(map_migration_error)?;
    let document: WorkspaceDocument = serde_json::from_value(migrated)
        .map_err(|source| StorageError::json("workspace document", source))?;
    document.validate()?;
    Ok(document)
}

/// Parses JSON bytes, migrates the document to the current schema, deserializes and validates it.
///
/// # Errors
///
/// Returns [`StorageError::Json`] when `bytes` are not valid JSON, plus the errors documented on
/// [`document_from_value`].
pub fn document_from_slice(bytes: &[u8]) -> Result<WorkspaceDocument, StorageError> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|source| StorageError::json("workspace document", source))?;
    document_from_value(value)
}

/// Maps a migration error to the public storage error, preserving future-version errors.
pub(crate) fn map_migration_error(error: MigrationError) -> StorageError {
    match error {
        MigrationError::UnsupportedVersion { found, supported } => {
            StorageError::UnsupportedSchemaVersion { found, supported }
        }
        other => StorageError::Migration(other),
    }
}

/// Converts a legacy v0 watchlist array (`symbols` as bare strings) to v1 `entries`.
fn convert_v0_watchlists(raw: Option<Value>) -> Result<Value, String> {
    let Some(raw) = raw else {
        return Ok(Value::Array(Vec::new()));
    };
    let list = raw
        .as_array()
        .ok_or_else(|| "watchlists must be an array".to_owned())?;
    let mut converted = Vec::new();
    for (index, item) in list.iter().enumerate() {
        let watchlist = item
            .as_object()
            .ok_or_else(|| format!("watchlists[{index}] must be an object"))?;
        let id = watchlist
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("watchlists[{index}].id must be a string"))?;
        let name = watchlist
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("watchlists[{index}].name must be a string"))?;
        let symbols = watchlist
            .get("symbols")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                format!("watchlists[{index}].symbols must be an array of symbol strings")
            })?;
        let mut entries = Vec::new();
        for (symbol_index, symbol) in symbols.iter().enumerate() {
            let symbol = symbol.as_str().ok_or_else(|| {
                format!("watchlists[{index}].symbols[{symbol_index}] must be a string")
            })?;
            entries.push(serde_json::json!({
                "symbol": symbol,
                "venue": Value::Null,
                "timeframe": "1m",
                "dataset_id": Value::Null,
            }));
        }
        converted.push(serde_json::json!({
            "id": id,
            "name": name,
            "entries": entries,
        }));
    }
    Ok(Value::Array(converted))
}

/// Converts the legacy singular v0 `layout` object to a v1 [`Layout`].
fn convert_v0_layout(layout: &Map<String, Value>) -> Result<Layout, String> {
    let id = layout
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "layout.id must be a string".to_owned())?;
    let name = match layout.get("name") {
        None | Some(Value::Null) => "Default",
        Some(Value::String(name)) => name.as_str(),
        Some(_) => return Err("layout.name must be a string".to_owned()),
    };
    let symbol = match layout.get("symbol") {
        None | Some(Value::Null) => None,
        Some(Value::String(symbol)) => Some(symbol.as_str()),
        Some(_) => return Err("layout.symbol must be a string or null".to_owned()),
    };
    let timeframe = match layout.get("timeframe") {
        None | Some(Value::Null) => "1m",
        Some(Value::String(timeframe)) => timeframe.as_str(),
        Some(_) => return Err("layout.timeframe must be a string or null".to_owned()),
    };
    let pane_count = match layout.get("panes") {
        None | Some(Value::Null) => 1usize,
        Some(value) => {
            let count = value
                .as_u64()
                .ok_or_else(|| "layout.panes must be a non-negative integer".to_owned())?;
            let count =
                usize::try_from(count).map_err(|_| "layout.panes is out of range".to_owned())?;
            if count > MAX_PANES_PER_LAYOUT {
                return Err(format!(
                    "layout.panes {count} exceeds the maximum of {MAX_PANES_PER_LAYOUT} panes"
                ));
            }
            count
        }
    };
    let pane_count = pane_count.max(1);
    let mut panes = Vec::with_capacity(pane_count);
    for index in 0..pane_count {
        let series = if index == 0 {
            symbol.map(|symbol| SeriesRef {
                symbol: symbol.to_owned(),
                timeframe: timeframe.to_owned(),
                ..SeriesRef::default()
            })
        } else {
            None
        };
        panes.push(Pane {
            id: format!("pane-{}", index + 1),
            title: None,
            series,
        });
    }
    Ok(Layout {
        id: id.to_owned(),
        name: name.to_owned(),
        active_pane: 0,
        panes,
    })
}

/// Built-in migration from the v0 draft workspace to schema v1.
///
/// v0 differences handled here:
///
/// - no `schema_version` field (or `schema_version: 0`);
/// - watchlists store bare symbol strings in `symbols` instead of series reference objects in
///   `entries` (each becomes `{ symbol, venue: null, timeframe: "1m", dataset_id: null }`);
/// - a single `layout` object with a `panes` count and one series instead of `layouts` with
///   explicit pane objects (pane 1 receives the series, remaining panes start empty; a missing
///   `active_layout` becomes the converted layout's id; a pane count of 0 becomes 1).
///
/// Other sections (preferences, studies, drawings, alerts, datasets) already use their v1 shape;
/// fields missing from them are filled in by serde defaults.
fn migrate_v0_to_v1(mut value: Value) -> Result<Value, String> {
    let object = value
        .as_object_mut()
        .ok_or_else(|| "workspace document must be a JSON object".to_owned())?;
    if object.contains_key("layouts") {
        return Err("v0 workspace documents must not contain 'layouts'".to_owned());
    }
    let watchlists = convert_v0_watchlists(object.remove("watchlists"))?;
    object.insert("watchlists".into(), watchlists);

    let legacy_layout = object.remove("layout");
    let converted_layout = match legacy_layout {
        None | Some(Value::Null) => None,
        Some(Value::Object(layout)) => Some(convert_v0_layout(&layout)?),
        Some(_) => return Err("layout must be a JSON object or null".to_owned()),
    };
    let active_missing = matches!(object.get("active_layout"), None | Some(Value::Null));
    let mut layouts = Vec::new();
    if let Some(layout) = converted_layout {
        if active_missing {
            object.insert("active_layout".into(), Value::String(layout.id.clone()));
        }
        layouts.push(layout);
    }
    let layouts_value = serde_json::to_value(layouts).map_err(|error| error.to_string())?;
    object.insert("layouts".into(), layouts_value);
    object.insert("schema_version".into(), Value::from(1));
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::sample_document;
    use crate::workspace::{AlertCondition, Theme};
    use serde_json::json;

    fn v0_fixture() -> Value {
        json!({
            "preferences": { "theme": "light", "timezone": "Europe/Berlin", "show_grid": false },
            "watchlists": [
                { "id": "majors", "name": "Majors", "symbols": ["BTCUSDT", "ETHUSDT"] },
                { "id": "empty", "name": "Empty", "symbols": [] }
            ],
            "layout": { "id": "classic", "name": "Classic", "symbol": "BTCUSDT", "timeframe": "15m", "panes": 2 },
            "alerts": [
                {
                    "id": "alert-1",
                    "name": "Breakout",
                    "series": { "symbol": "BTCUSDT", "timeframe": "15m" },
                    "condition": { "price_cross_above": { "price": 70000.0 } }
                }
            ],
            "drawings": [
                { "id": "d1", "tool": "horizontal_line", "anchors": [{ "time_ms": 1000, "price": 12.5 }] }
            ],
            "legacy_note": "ignored"
        })
    }

    fn expect_step_failure(value: Value) -> String {
        match document_from_value(value) {
            Err(StorageError::Migration(MigrationError::StepFailed { from, to, reason })) => {
                assert_eq!((from, to), (0, 1));
                reason
            }
            other => panic!("expected migration step failure, got {other:?}"),
        }
    }

    fn step_1_to_2(mut value: Value) -> Result<Value, String> {
        let object = value.as_object_mut().ok_or("object expected")?;
        object.insert("from_v2".into(), json!(true));
        Ok(value)
    }

    fn step_2_to_3(mut value: Value) -> Result<Value, String> {
        let object = value.as_object_mut().ok_or("object expected")?;
        object.insert("from_v3".into(), json!(true));
        Ok(value)
    }

    fn identity_step(value: Value) -> Result<Value, String> {
        Ok(value)
    }

    fn failing_step(_value: Value) -> Result<Value, String> {
        Err("boom".into())
    }

    fn non_object_step(_value: Value) -> Result<Value, String> {
        Ok(json!([1, 2, 3]))
    }

    #[test]
    fn builtin_registry_migrates_v0_draft_to_v1() {
        let document = document_from_value(v0_fixture()).expect("v0 document migrates");
        assert_eq!(document.schema_version, 1);

        assert_eq!(document.preferences.theme, Theme::Light);
        assert_eq!(document.preferences.timezone, "Europe/Berlin");
        assert!(!document.preferences.show_grid);
        assert!(document.preferences.show_crosshair);
        assert_eq!(document.preferences.default_timeframe, "1m");
        assert!((document.preferences.font_size_px - 13.0).abs() < f32::EPSILON);

        assert_eq!(document.watchlists.len(), 2);
        assert_eq!(document.watchlists[0].id, "majors");
        assert_eq!(document.watchlists[0].name, "Majors");
        assert_eq!(document.watchlists[0].entries.len(), 2);
        assert_eq!(document.watchlists[0].entries[0].symbol, "BTCUSDT");
        assert_eq!(document.watchlists[0].entries[0].venue, None);
        assert_eq!(document.watchlists[0].entries[0].timeframe, "1m");
        assert_eq!(document.watchlists[0].entries[0].dataset_id, None);
        assert_eq!(document.watchlists[0].entries[1].symbol, "ETHUSDT");
        assert_eq!(document.watchlists[1].id, "empty");
        assert!(document.watchlists[1].entries.is_empty());

        assert_eq!(document.layouts.len(), 1);
        let layout = &document.layouts[0];
        assert_eq!(layout.id, "classic");
        assert_eq!(layout.name, "Classic");
        assert_eq!(layout.active_pane, 0);
        assert_eq!(layout.panes.len(), 2);
        assert_eq!(layout.panes[0].id, "pane-1");
        assert_eq!(layout.panes[1].id, "pane-2");
        let series = layout.panes[0].series.as_ref().expect("first pane series");
        assert_eq!(series.symbol, "BTCUSDT");
        assert_eq!(series.timeframe, "15m");
        assert_eq!(series.venue, None);
        assert_eq!(series.dataset_id, None);
        assert_eq!(layout.panes[1].series, None);
        assert_eq!(document.active_layout.as_deref(), Some("classic"));

        assert_eq!(document.alerts.len(), 1);
        assert_eq!(document.alerts[0].series.timeframe, "15m");
        assert_eq!(
            document.alerts[0].condition,
            AlertCondition::PriceCrossAbove { price: 70_000.0 }
        );
        assert!(document.alerts[0].enabled);
        assert!(!document.alerts[0].once);

        assert_eq!(document.drawings.len(), 1);
        assert_eq!(document.drawings[0].created_at_ms, 0);
        assert!(document.drawings[0].visible);
        assert_eq!(document.drawings[0].anchors[0].price, 12.5);
        assert!(document.studies.is_empty());
        assert!(document.datasets.is_empty());
    }

    #[test]
    fn v0_migration_defaults_and_optional_layout_fields() {
        let document = document_from_value(json!({"schema_version": 0, "layout": null}))
            .expect("explicit zero version migrates");
        assert_eq!(document.schema_version, 1);
        assert!(document.layouts.is_empty());
        assert_eq!(document.active_layout, None);
        assert!(document.watchlists.is_empty());
        assert_eq!(
            document.preferences,
            crate::workspace::Preferences::default()
        );

        let document = document_from_value(json!({"layout": {"id": "l1", "panes": 0}}))
            .expect("zero panes become one pane");
        let layout = &document.layouts[0];
        assert_eq!(layout.name, "Default");
        assert_eq!(layout.panes.len(), 1);
        assert_eq!(layout.panes[0].series, None);
        assert_eq!(document.active_layout.as_deref(), Some("l1"));

        let document = document_from_value(json!({
            "layout": {"id": "l1", "symbol": "ETHUSDT"},
            "active_layout": "l1"
        }))
        .expect("default timeframe and explicit active layout");
        let series = document.layouts[0].panes[0]
            .series
            .as_ref()
            .expect("series");
        assert_eq!(series.symbol, "ETHUSDT");
        assert_eq!(series.timeframe, "1m");
        assert_eq!(document.active_layout.as_deref(), Some("l1"));

        // A migrated document that references a missing active layout is rejected by validation.
        let error = document_from_value(json!({"active_layout": "ghost"})).expect_err("dangling");
        assert!(matches!(error, StorageError::Validation(_)));

        // The builtin registry is deterministic and reports v1 as its newest version.
        let registry = MigrationRegistry::builtin();
        assert_eq!(registry.latest_version(), SCHEMA_VERSION);
        assert_eq!(registry.migrations().len(), 1);
        assert_eq!(registry.migrations()[0].from_version(), 0);
        assert_eq!(registry.migrations()[0].to_version(), 1);
        assert!(!registry.migrations()[0].description().is_empty());
    }

    #[test]
    fn v0_migration_reports_malformed_inputs_as_step_failures() {
        assert!(
            expect_step_failure(json!({"watchlists": {}})).contains("watchlists must be an array")
        );
        assert!(
            expect_step_failure(json!({"watchlists": [{"id": "w", "name": "W"}]}))
                .contains("watchlists[0].symbols must be an array")
        );
        assert!(
            expect_step_failure(json!({"watchlists": [{"id": "w", "name": "W", "symbols": [1]}]}))
                .contains("watchlists[0].symbols[0] must be a string")
        );
        assert!(expect_step_failure(json!({"watchlists": ["oops"]})).contains("must be an object"));
        assert!(
            expect_step_failure(json!({"watchlists": [{"id": 5, "name": "W", "symbols": []}]}))
                .contains("watchlists[0].id must be a string")
        );
        assert!(
            expect_step_failure(json!({"watchlists": [{"id": "w", "name": null, "symbols": []}]}))
                .contains("watchlists[0].name must be a string")
        );
        assert!(expect_step_failure(json!({"layouts": []})).contains("must not contain 'layouts'"));
        assert!(
            expect_step_failure(json!({"layout": 5}))
                .contains("layout must be a JSON object or null")
        );
        assert!(
            expect_step_failure(json!({"layout": {"name": "NoId"}}))
                .contains("layout.id must be a string")
        );
        assert!(
            expect_step_failure(json!({"layout": {"id": "l", "name": 5}})).contains("layout.name")
        );
        assert!(
            expect_step_failure(json!({"layout": {"id": "l", "symbol": 5}}))
                .contains("layout.symbol")
        );
        assert!(
            expect_step_failure(json!({"layout": {"id": "l", "timeframe": 5}}))
                .contains("layout.timeframe")
        );
        assert!(
            expect_step_failure(json!({"layout": {"id": "l", "panes": -1}}))
                .contains("non-negative integer")
        );
        assert!(
            expect_step_failure(json!({"layout": {"id": "l", "panes": 1.5}}))
                .contains("non-negative integer")
        );
        assert!(
            expect_step_failure(json!({"layout": {"id": "l", "panes": 33}}))
                .contains("exceeds the maximum")
        );
        assert!(
            expect_step_failure(json!({"layout": {"id": "l", "panes": 4_294_967_296u64}}))
                .contains("exceeds the maximum")
        );
    }

    #[test]
    fn schema_version_detection_covers_missing_null_valid_and_invalid_values() {
        assert_eq!(detect_schema_version(&json!({})), Ok(0));
        assert_eq!(
            detect_schema_version(&json!({"schema_version": null})),
            Ok(0)
        );
        assert_eq!(detect_schema_version(&json!({"schema_version": 1})), Ok(1));
        assert_eq!(detect_schema_version(&json!({"schema_version": 7})), Ok(7));
        assert_eq!(
            detect_schema_version(&json!({"schema_version": u32::MAX})),
            Ok(u32::MAX)
        );
        assert!(matches!(
            detect_schema_version(&json!({"schema_version": "1"})),
            Err(MigrationError::InvalidSchemaVersion { .. })
        ));
        assert!(matches!(
            detect_schema_version(&json!({"schema_version": -1})),
            Err(MigrationError::InvalidSchemaVersion { .. })
        ));
        assert!(matches!(
            detect_schema_version(&json!({"schema_version": 1.5})),
            Err(MigrationError::InvalidSchemaVersion { .. })
        ));
        assert!(matches!(
            detect_schema_version(&json!({"schema_version": 4_294_967_296u64})),
            Err(MigrationError::InvalidSchemaVersion { .. })
        ));
        assert!(matches!(
            detect_schema_version(&json!([1, 2, 3])),
            Err(MigrationError::InvalidSchemaVersion { .. })
        ));
        assert!(
            MigrationError::InvalidSchemaVersion {
                reason: "bad".into()
            }
            .to_string()
            .contains("bad")
        );
    }

    #[test]
    fn future_schema_versions_are_rejected_before_deserialization() {
        assert!(matches!(
            document_from_value(json!({"schema_version": 2})),
            Err(StorageError::UnsupportedSchemaVersion {
                found: 2,
                supported: 1
            })
        ));
        assert!(matches!(
            document_from_value(json!({"schema_version": 99, "layouts": "not-even-an-array"})),
            Err(StorageError::UnsupportedSchemaVersion {
                found: 99,
                supported: 1
            })
        ));
        let error =
            document_from_value(json!({"schema_version": 3})).expect_err("future version rejected");
        assert!(error.to_string().contains("schema version 3"));
        assert!(error.to_string().contains("supported version 1"));
    }

    #[test]
    fn registry_chains_steps_and_validates_registration() {
        let mut registry = MigrationRegistry::new();
        assert_eq!(registry.latest_version(), 0);
        assert_eq!(
            registry
                .migrate(json!({}))
                .expect("empty registry is a no-op"),
            json!({})
        );

        assert!(matches!(
            registry.register(Migration::new(0, 2, "jump", identity_step)),
            Err(MigrationError::InvalidRegistration { .. })
        ));
        assert!(matches!(
            registry.register(Migration::new(u32::MAX, 0, "wrap", identity_step)),
            Err(MigrationError::InvalidRegistration { .. })
        ));
        registry
            .register(Migration::new(0, 1, "first", identity_step))
            .expect("register 0 -> 1");
        assert!(matches!(
            registry.register(Migration::new(0, 1, "duplicate", identity_step)),
            Err(MigrationError::InvalidRegistration { .. })
        ));

        registry
            .register(Migration::new(2, 3, "third", step_2_to_3))
            .expect("register 2 -> 3");
        registry
            .register(Migration::new(1, 2, "second", step_1_to_2))
            .expect("register 1 -> 2");
        assert_eq!(registry.latest_version(), 3);

        let migrated = registry.migrate(json!({"payload": 7})).expect("full chain");
        assert_eq!(
            migrated,
            json!({"payload": 7, "from_v2": true, "from_v3": true, "schema_version": 3})
        );
        let partial = registry
            .migrate(json!({"schema_version": 1, "payload": "x"}))
            .expect("partial chain");
        assert_eq!(partial["schema_version"], json!(3));
        assert_eq!(partial.get("from_v2"), Some(&json!(true)));
        assert_eq!(partial.get("from_v3"), Some(&json!(true)));
        assert_eq!(
            registry.migrate(json!({"schema_version": 4})),
            Err(MigrationError::UnsupportedVersion {
                found: 4,
                supported: 3
            })
        );

        let mut gapped = MigrationRegistry::new();
        gapped
            .register(Migration::new(1, 2, "second", step_1_to_2))
            .expect("register");
        assert_eq!(
            gapped.migrate(json!({})),
            Err(MigrationError::MissingStep { from: 0 })
        );
        assert!(
            MigrationError::MissingStep { from: 2 }
                .to_string()
                .contains("version 2")
        );

        let mut failing = MigrationRegistry::new();
        failing
            .register(Migration::new(0, 1, "fails", failing_step))
            .expect("register");
        assert_eq!(
            failing.migrate(json!({})),
            Err(MigrationError::StepFailed {
                from: 0,
                to: 1,
                reason: "boom".into()
            })
        );
        assert!(
            MigrationError::StepFailed {
                from: 0,
                to: 1,
                reason: "boom".into()
            }
            .to_string()
            .contains("boom")
        );

        let mut non_object = MigrationRegistry::new();
        non_object
            .register(Migration::new(0, 1, "array", non_object_step))
            .expect("register");
        assert!(matches!(
            non_object.migrate(json!({})),
            Err(MigrationError::StepFailed { from: 0, to: 1, .. })
        ));

        assert!(
            MigrationError::InvalidRegistration { reason: "x".into() }
                .to_string()
                .contains("x")
        );
        assert!(
            MigrationError::UnsupportedVersion {
                found: 5,
                supported: 2
            }
            .to_string()
            .contains("version 5")
        );
    }

    #[test]
    fn document_from_value_and_slice_validate_business_rules() {
        let error = document_from_value(json!({
            "schema_version": 1,
            "layouts": [{ "id": "x", "name": "X", "panes": [] }]
        }))
        .expect_err("empty panes are invalid");
        assert!(matches!(
            &error,
            StorageError::Validation(validation) if validation.has_issue_at("layouts[0].panes")
        ));
        assert!(error.to_string().contains("layouts[0].panes"));

        assert!(matches!(
            document_from_slice(b"not json"),
            Err(StorageError::Json { .. })
        ));
        assert!(matches!(
            document_from_slice(b""),
            Err(StorageError::Json { .. })
        ));
        assert!(matches!(
            document_from_slice(b"[]"),
            Err(StorageError::Migration(
                MigrationError::InvalidSchemaVersion { .. }
            ))
        ));
        assert!(matches!(
            document_from_value(json!({"schema_version": "1"})),
            Err(StorageError::Migration(
                MigrationError::InvalidSchemaVersion { .. }
            ))
        ));

        let sample = sample_document();
        let bytes = serde_json::to_vec(&sample).expect("serialize sample");
        let restored = document_from_slice(&bytes).expect("valid slice");
        assert_eq!(restored, sample);

        let pretty = serde_json::to_string_pretty(&sample).expect("pretty sample");
        let restored = document_from_slice(pretty.as_bytes()).expect("pretty slice");
        assert_eq!(restored, sample);
    }
}
