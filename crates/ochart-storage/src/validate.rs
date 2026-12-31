//! Validation rules for the workspace document schema.
//!
//! Every rule here is pure and deterministic. Issues are collected (up to
//! [`MAX_REPORTED_ISSUES`]) rather than failing on the first problem so a user sees everything
//! that is wrong with an untrusted or hand-edited workspace file at once.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

use ochart_core::Timeframe;

use crate::error::{ValidationError, ValidationIssue};
use crate::workspace::{
    AlertCondition, AlertRecord, DatasetRecord, Drawing, Layout, MAX_ALERTS, MAX_DATASET_PATH_LEN,
    MAX_DATASETS, MAX_DRAWING_ANCHORS, MAX_DRAWINGS, MAX_FONT_SIZE_PX, MAX_ID_LEN, MAX_LAYOUTS,
    MAX_LINE_WIDTH, MAX_NAME_LEN, MAX_PANES_PER_LAYOUT, MAX_RECENT_SYMBOLS, MAX_REPORTED_ISSUES,
    MAX_SETTING_KEY_LEN, MAX_SETTING_STRING_LEN, MAX_SETTINGS_PER_STUDY, MAX_STUDIES,
    MAX_SYMBOL_LEN, MAX_TEXT_LEN, MAX_UI_SCALE, MAX_WATCHLIST_ENTRIES, MAX_WATCHLISTS,
    MIN_FONT_SIZE_PX, MIN_LINE_WIDTH, MIN_UI_SCALE, Pane, Preferences, SCHEMA_VERSION, SeriesRef,
    SettingValue, StudyInstance, Watchlist, WorkspaceDocument,
};

const INVALID_ID_MESSAGE: &str = "must be 1-64 bytes, start with an ASCII letter or digit and contain only letters, digits or '-', '_', '.', ':'";
const INVALID_SYMBOL_MESSAGE: &str = "must be 1-64 bytes, start with an ASCII letter or digit and contain only letters, digits or '-', '_', '.', '/', '^', ':'";
const INVALID_VENUE_MESSAGE: &str = "must be 1-32 bytes, start with an ASCII letter or digit and contain only letters, digits or '-', '_', '.'";
const INVALID_TOOL_MESSAGE: &str = "must be 1-64 bytes, start with an ASCII letter and contain only letters, digits or '_', '-', '.'";
const INVALID_SETTING_KEY_MESSAGE: &str = "must be 1-64 bytes, start with an ASCII letter or digit and contain only letters, digits or '_', '-', '.'";
const UNKNOWN_TIMEFRAME_MESSAGE: &str =
    "must be one of the supported timeframe codes: 1m, 5m, 15m, 30m, 1h, 4h, 1d, 1w";

/// Accumulates validation issues while enforcing the reporting cap.
pub(crate) struct Issues {
    items: Vec<ValidationIssue>,
}

impl Issues {
    /// Creates an empty issue list.
    pub(crate) fn new() -> Self {
        Self { items: Vec::new() }
    }

    /// Records an issue unless the reporting cap has been reached.
    pub(crate) fn push(&mut self, path: impl Into<String>, message: impl Into<String>) {
        if self.items.len() < MAX_REPORTED_ISSUES {
            self.items.push(ValidationIssue::new(path, message));
        }
    }

    /// Converts the collected issues into a result.
    pub(crate) fn finish(self) -> Result<(), ValidationError> {
        if self.items.is_empty() {
            Ok(())
        } else {
            Err(ValidationError::new(self.items))
        }
    }
}

impl WorkspaceDocument {
    /// Validates the complete document against every schema rule.
    ///
    /// Returns a [`ValidationError`] listing up to [`MAX_REPORTED_ISSUES`] issues with JSON-style
    /// paths. Validation checks:
    ///
    /// - `schema_version` equals [`SCHEMA_VERSION`];
    /// - identifiers, names, symbols, timezones, dataset paths and checksums follow their
    ///   character and length rules;
    /// - identifiers are unique inside each collection (pane identifiers inside each layout);
    /// - every timeframe is a supported [`ochart_core::Timeframe`] code;
    /// - every floating-point value is finite and inside its documented range;
    /// - layouts have 1..=[`MAX_PANES_PER_LAYOUT`] panes and a valid `active_pane`;
    /// - `active_layout` references an existing layout;
    /// - studies and drawings bound to `layout_id`/`pane_id` reference existing layouts and panes
    ///   (`pane_id` requires `layout_id`);
    /// - collection sizes respect their caps.
    ///
    /// # Errors
    ///
    /// Returns [`ValidationError`] when any rule is violated.
    pub fn validate(&self) -> Result<(), ValidationError> {
        let mut issues = Issues::new();
        self.validate_into(&mut issues);
        issues.finish()
    }

    fn validate_into(&self, issues: &mut Issues) {
        if self.schema_version != SCHEMA_VERSION {
            issues.push(
                "schema_version",
                format!(
                    "expected schema version {SCHEMA_VERSION}, found {}",
                    self.schema_version
                ),
            );
        }
        validate_preferences(&self.preferences, issues);
        validate_watchlists(&self.watchlists, issues);
        let panes_by_layout = validate_layouts(&self.layouts, issues);
        if let Some(active_layout) = &self.active_layout
            && !panes_by_layout.contains_key(active_layout.as_str())
        {
            issues.push(
                "active_layout",
                format!("references unknown layout {}", quoted(active_layout)),
            );
        }
        validate_studies(&self.studies, &panes_by_layout, issues);
        validate_drawings(&self.drawings, &panes_by_layout, issues);
        validate_alerts(&self.alerts, issues);
        validate_datasets(&self.datasets, issues);
    }
}

impl Preferences {
    /// Validates the preference block.
    pub(crate) fn validate_into(&self, base: &str, issues: &mut Issues) {
        if !is_valid_timezone(&self.timezone) {
            issues.push(
                field(base, "timezone"),
                "must be 1-64 bytes, start with an ASCII letter or digit and contain only letters, digits or '/', '_', '-', '+'",
            );
        }
        validate_timeframe(
            &self.default_timeframe,
            &field(base, "default_timeframe"),
            issues,
        );
        validate_float_in_range(
            self.ui_scale,
            MIN_UI_SCALE..=MAX_UI_SCALE,
            &field(base, "ui_scale"),
            issues,
        );
        validate_float_in_range(
            self.font_size_px,
            MIN_FONT_SIZE_PX..=MAX_FONT_SIZE_PX,
            &field(base, "font_size_px"),
            issues,
        );
        if self.recent_symbols.len() > MAX_RECENT_SYMBOLS {
            issues.push(
                field(base, "recent_symbols"),
                format!(
                    "must contain at most {MAX_RECENT_SYMBOLS} symbols, found {}",
                    self.recent_symbols.len()
                ),
            );
        }
        for (index, symbol) in self.recent_symbols.iter().enumerate() {
            if !is_valid_symbol(symbol) {
                issues.push(
                    index_path(&field(base, "recent_symbols"), index),
                    INVALID_SYMBOL_MESSAGE,
                );
            }
        }
    }
}

/// Returns true when `value` is a valid generic identifier.
pub(crate) fn is_valid_id(value: &str) -> bool {
    is_valid_chars(value, MAX_ID_LEN, |character| {
        character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | ':')
    })
}

/// Returns true when `value` is a valid drawing tool identifier.
pub(crate) fn is_valid_tool(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_ID_LEN {
        return false;
    }
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
        })
}

/// Returns true when `value` is a valid study setting key.
pub(crate) fn is_valid_setting_key(value: &str) -> bool {
    is_valid_chars(value, MAX_SETTING_KEY_LEN, |character| {
        character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
    })
}

/// Returns true when `value` is a valid instrument symbol.
pub(crate) fn is_valid_symbol(value: &str) -> bool {
    is_valid_chars(value, MAX_SYMBOL_LEN, |character| {
        character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | '/' | '^' | ':')
    })
}

/// Returns true when `value` is a valid venue or adapter identifier.
pub(crate) fn is_valid_venue(value: &str) -> bool {
    is_valid_chars(value, 32, |character| {
        character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
    })
}

/// Returns true when `value` looks like an IANA timezone name.
pub(crate) fn is_valid_timezone(value: &str) -> bool {
    is_valid_chars(value, 64, |character| {
        character.is_ascii_alphanumeric() || matches!(character, '/' | '_' | '-' | '+')
    })
}

/// Returns true when `value` is a safe relative dataset path using `/` separators.
pub(crate) fn is_valid_relative_dataset_path(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_DATASET_PATH_LEN || value.starts_with('/') {
        return false;
    }
    value.split('/').all(|segment| {
        !segment.is_empty()
            && segment != "."
            && segment != ".."
            && segment.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
            })
    })
}

/// Returns true when `value` is exactly 64 lowercase hexadecimal characters.
pub(crate) fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Returns true when `value` is a non-empty identifier-like value of at most `max_len` bytes.
fn is_valid_chars(value: &str, max_len: usize, mut allowed_rest: impl FnMut(char) -> bool) -> bool {
    if value.is_empty() || value.len() > max_len {
        return false;
    }
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    first.is_ascii_alphanumeric() && characters.all(&mut allowed_rest)
}

/// Formats a bounded, quoted preview of an untrusted string for error messages.
fn quoted(value: &str) -> String {
    const PREVIEW_CHARS: usize = 40;
    let preview: String = value.chars().take(PREVIEW_CHARS).collect();
    if preview.len() < value.len() {
        format!("'{preview}...'")
    } else {
        format!("'{preview}'")
    }
}

fn field(base: &str, name: &str) -> String {
    if base.is_empty() {
        name.to_owned()
    } else {
        format!("{base}.{name}")
    }
}

fn index_path(base: &str, index: usize) -> String {
    format!("{base}[{index}]")
}

fn validate_preferences(preferences: &Preferences, issues: &mut Issues) {
    preferences.validate_into("preferences", issues);
}

fn validate_float_in_range(
    value: f32,
    range: RangeInclusive<f32>,
    path: &str,
    issues: &mut Issues,
) {
    if !value.is_finite() || !range.contains(&value) {
        issues.push(
            path,
            format!(
                "must be a finite number between {} and {}",
                range.start(),
                range.end()
            ),
        );
    }
}

fn validate_timeframe(code: &str, path: &str, issues: &mut Issues) {
    if code.parse::<Timeframe>().is_err() {
        let message = if code.len() <= MAX_ID_LEN && !code.chars().any(char::is_control) {
            format!(
                "unknown timeframe {}; {UNKNOWN_TIMEFRAME_MESSAGE}",
                quoted(code)
            )
        } else {
            UNKNOWN_TIMEFRAME_MESSAGE.to_owned()
        };
        issues.push(path, message);
    }
}

fn validate_unique_id<'a>(
    id: &'a str,
    seen: &mut BTreeSet<&'a str>,
    kind: &str,
    path: &str,
    issues: &mut Issues,
) -> bool {
    if !is_valid_id(id) {
        issues.push(path, INVALID_ID_MESSAGE);
        return false;
    }
    if !seen.insert(id) {
        issues.push(path, format!("duplicate {kind} id {}", quoted(id)));
    }
    true
}

fn validate_name(value: &str, path: &str, issues: &mut Issues) {
    if value.trim().is_empty() || value.len() > MAX_NAME_LEN || value.chars().any(char::is_control)
    {
        issues.push(
            path,
            format!(
                "must be non-empty, at most {MAX_NAME_LEN} bytes and contain no control characters"
            ),
        );
    }
}

fn is_valid_free_text(value: &str, max_len: usize) -> bool {
    value.len() <= max_len
        && !value
            .chars()
            .any(|character| character.is_control() && character != '\n' && character != '\t')
}

fn is_valid_single_line(value: &str, max_len: usize) -> bool {
    value.len() <= max_len && !value.chars().any(char::is_control)
}

fn validate_series_ref(series: &SeriesRef, base: &str, issues: &mut Issues) {
    if !is_valid_symbol(&series.symbol) {
        issues.push(field(base, "symbol"), INVALID_SYMBOL_MESSAGE);
    }
    if let Some(venue) = &series.venue
        && !is_valid_venue(venue)
    {
        issues.push(field(base, "venue"), INVALID_VENUE_MESSAGE);
    }
    validate_timeframe(&series.timeframe, &field(base, "timeframe"), issues);
    if let Some(dataset_id) = &series.dataset_id
        && !is_valid_id(dataset_id)
    {
        issues.push(field(base, "dataset_id"), INVALID_ID_MESSAGE);
    }
}

fn validate_layouts<'a>(
    layouts: &'a [Layout],
    issues: &mut Issues,
) -> BTreeMap<&'a str, BTreeSet<&'a str>> {
    let mut panes_by_layout: BTreeMap<&'a str, BTreeSet<&'a str>> = BTreeMap::new();
    if layouts.len() > MAX_LAYOUTS {
        issues.push(
            "layouts",
            format!(
                "must contain at most {MAX_LAYOUTS} layouts, found {}",
                layouts.len()
            ),
        );
    }
    let mut seen_layouts: BTreeSet<&'a str> = BTreeSet::new();
    for (layout_index, layout) in layouts.iter().enumerate() {
        let base = index_path("layouts", layout_index);
        let valid_id = validate_unique_id(
            &layout.id,
            &mut seen_layouts,
            "layout",
            &field(&base, "id"),
            issues,
        );
        validate_name(&layout.name, &field(&base, "name"), issues);
        if layout.panes.is_empty() {
            issues.push(field(&base, "panes"), "must contain at least one pane");
        } else if layout.panes.len() > MAX_PANES_PER_LAYOUT {
            issues.push(
                field(&base, "panes"),
                format!(
                    "must contain at most {MAX_PANES_PER_LAYOUT} panes, found {}",
                    layout.panes.len()
                ),
            );
        }
        if layout.active_pane >= layout.panes.len() {
            issues.push(
                field(&base, "active_pane"),
                format!(
                    "index {} is out of range for {} panes",
                    layout.active_pane,
                    layout.panes.len()
                ),
            );
        }
        let mut seen_panes: BTreeSet<&'a str> = BTreeSet::new();
        for (pane_index, pane) in layout.panes.iter().enumerate() {
            validate_pane(
                pane,
                &index_path(&field(&base, "panes"), pane_index),
                &mut seen_panes,
                issues,
            );
        }
        if valid_id {
            panes_by_layout.insert(layout.id.as_str(), seen_panes);
        }
    }
    panes_by_layout
}

fn validate_pane<'a>(
    pane: &'a Pane,
    base: &str,
    seen_panes: &mut BTreeSet<&'a str>,
    issues: &mut Issues,
) {
    validate_unique_id(&pane.id, seen_panes, "pane", &field(base, "id"), issues);
    if let Some(title) = &pane.title {
        validate_name(title, &field(base, "title"), issues);
    }
    if let Some(series) = &pane.series {
        validate_series_ref(series, &field(base, "series"), issues);
    }
}

fn validate_binding(
    layout_id: &Option<String>,
    pane_id: &Option<String>,
    layouts: &BTreeMap<&str, BTreeSet<&str>>,
    base: &str,
    issues: &mut Issues,
) {
    match (layout_id.as_deref(), pane_id.as_deref()) {
        (None, None) => {}
        (None, Some(_)) => issues.push(
            field(base, "pane_id"),
            "pane_id requires layout_id to be set",
        ),
        (Some(layout), None) => {
            if !layouts.contains_key(layout) {
                issues.push(
                    field(base, "layout_id"),
                    format!("references unknown layout {}", quoted(layout)),
                );
            }
        }
        (Some(layout), Some(pane)) => match layouts.get(layout) {
            None => issues.push(
                field(base, "layout_id"),
                format!("references unknown layout {}", quoted(layout)),
            ),
            Some(panes) => {
                if !panes.contains(pane) {
                    issues.push(
                        field(base, "pane_id"),
                        format!(
                            "references unknown pane {} in layout {}",
                            quoted(pane),
                            quoted(layout)
                        ),
                    );
                }
            }
        },
    }
}

fn validate_studies(
    studies: &[StudyInstance],
    layouts: &BTreeMap<&str, BTreeSet<&str>>,
    issues: &mut Issues,
) {
    if studies.len() > MAX_STUDIES {
        issues.push(
            "studies",
            format!(
                "must contain at most {MAX_STUDIES} studies, found {}",
                studies.len()
            ),
        );
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for (index, study) in studies.iter().enumerate() {
        let base = index_path("studies", index);
        validate_unique_id(&study.id, &mut seen, "study", &field(&base, "id"), issues);
        if !is_valid_id(&study.indicator_id) {
            issues.push(field(&base, "indicator_id"), INVALID_ID_MESSAGE);
        }
        validate_binding(&study.layout_id, &study.pane_id, layouts, &base, issues);
        if let Some(label) = &study.label {
            validate_name(label, &field(&base, "label"), issues);
        }
        if study.settings.len() > MAX_SETTINGS_PER_STUDY {
            issues.push(
                field(&base, "settings"),
                format!(
                    "must contain at most {MAX_SETTINGS_PER_STUDY} settings, found {}",
                    study.settings.len()
                ),
            );
        }
        let settings_path = field(&base, "settings");
        for (key, value) in &study.settings {
            if !is_valid_setting_key(key) {
                issues.push(
                    &settings_path,
                    format!(
                        "setting key {} is invalid: {INVALID_SETTING_KEY_MESSAGE}",
                        quoted(key)
                    ),
                );
                continue;
            }
            match value {
                SettingValue::Bool(_) | SettingValue::Int(_) => {}
                SettingValue::Float(number) => {
                    if !number.is_finite() {
                        issues.push(
                            format!("{settings_path}.{key}"),
                            "float setting must be finite",
                        );
                    }
                }
                SettingValue::Text(text) => {
                    if text.len() > MAX_SETTING_STRING_LEN || text.chars().any(char::is_control) {
                        issues.push(
                            format!("{settings_path}.{key}"),
                            format!(
                                "text setting must be at most {MAX_SETTING_STRING_LEN} bytes and contain no control characters"
                            ),
                        );
                    }
                }
            }
        }
    }
}

fn validate_drawings(
    drawings: &[Drawing],
    layouts: &BTreeMap<&str, BTreeSet<&str>>,
    issues: &mut Issues,
) {
    if drawings.len() > MAX_DRAWINGS {
        issues.push(
            "drawings",
            format!(
                "must contain at most {MAX_DRAWINGS} drawings, found {}",
                drawings.len()
            ),
        );
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for (index, drawing) in drawings.iter().enumerate() {
        let base = index_path("drawings", index);
        validate_unique_id(
            &drawing.id,
            &mut seen,
            "drawing",
            &field(&base, "id"),
            issues,
        );
        if !is_valid_tool(&drawing.tool) {
            issues.push(field(&base, "tool"), INVALID_TOOL_MESSAGE);
        }
        validate_binding(&drawing.layout_id, &drawing.pane_id, layouts, &base, issues);
        if drawing.anchors.len() > MAX_DRAWING_ANCHORS {
            issues.push(
                field(&base, "anchors"),
                format!(
                    "must contain at most {MAX_DRAWING_ANCHORS} anchors, found {}",
                    drawing.anchors.len()
                ),
            );
        }
        for (anchor_index, anchor) in drawing.anchors.iter().enumerate() {
            if !anchor.price.is_finite() {
                issues.push(
                    format!("{base}.anchors[{anchor_index}].price"),
                    "price must be finite",
                );
            }
        }
        validate_float_in_range(
            drawing.style.line_width,
            MIN_LINE_WIDTH..=MAX_LINE_WIDTH,
            &field(&base, "style.line_width"),
            issues,
        );
        validate_float_in_range(
            drawing.style.font_size_px,
            MIN_FONT_SIZE_PX..=MAX_FONT_SIZE_PX,
            &field(&base, "style.font_size_px"),
            issues,
        );
        if let Some(venue) = &drawing.venue
            && !is_valid_venue(venue)
        {
            issues.push(field(&base, "venue"), INVALID_VENUE_MESSAGE);
        }
        if let Some(symbol) = &drawing.symbol
            && !is_valid_symbol(symbol)
        {
            issues.push(field(&base, "symbol"), INVALID_SYMBOL_MESSAGE);
        }
        if let Some(text) = &drawing.text
            && !is_valid_free_text(text, MAX_TEXT_LEN)
        {
            issues.push(
                field(&base, "text"),
                format!(
                    "must be at most {MAX_TEXT_LEN} bytes and contain no control characters other than newline or tab"
                ),
            );
        }
        validate_drawing_params(&drawing.params, &field(&base, "params"), issues);
    }
}

fn validate_drawing_params(
    params: &std::collections::BTreeMap<String, String>,
    base: &str,
    issues: &mut Issues,
) {
    if params.len() > MAX_SETTINGS_PER_STUDY {
        issues.push(
            base,
            format!(
                "must contain at most {MAX_SETTINGS_PER_STUDY} parameters, found {}",
                params.len()
            ),
        );
    }
    for (key, value) in params {
        if !is_valid_setting_key(key) {
            issues.push(field(base, key), "invalid parameter key");
        }
        if !is_valid_free_text(value, MAX_SETTING_STRING_LEN) {
            issues.push(
                field(base, key),
                format!(
                    "must be at most {MAX_SETTING_STRING_LEN} bytes and contain no control characters"
                ),
            );
        }
    }
}

fn validate_alerts(alerts: &[AlertRecord], issues: &mut Issues) {
    if alerts.len() > MAX_ALERTS {
        issues.push(
            "alerts",
            format!(
                "must contain at most {MAX_ALERTS} alerts, found {}",
                alerts.len()
            ),
        );
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for (index, alert) in alerts.iter().enumerate() {
        let base = index_path("alerts", index);
        validate_unique_id(&alert.id, &mut seen, "alert", &field(&base, "id"), issues);
        validate_name(&alert.name, &field(&base, "name"), issues);
        validate_series_ref(&alert.series, &field(&base, "series"), issues);
        let (variant, price) = match &alert.condition {
            AlertCondition::PriceCrossAbove { price } => ("price_cross_above", price),
            AlertCondition::PriceCrossBelow { price } => ("price_cross_below", price),
        };
        if !price.is_finite() {
            issues.push(
                format!("{base}.condition.{variant}.price"),
                "trigger price must be finite",
            );
        }
        if let Some(note) = &alert.note
            && !is_valid_free_text(note, MAX_TEXT_LEN)
        {
            issues.push(
                field(&base, "note"),
                format!(
                    "must be at most {MAX_TEXT_LEN} bytes and contain no control characters other than newline or tab"
                ),
            );
        }
    }
}

fn validate_datasets(datasets: &[DatasetRecord], issues: &mut Issues) {
    if datasets.len() > MAX_DATASETS {
        issues.push(
            "datasets",
            format!(
                "must contain at most {MAX_DATASETS} datasets, found {}",
                datasets.len()
            ),
        );
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for (index, dataset) in datasets.iter().enumerate() {
        let base = index_path("datasets", index);
        validate_unique_id(
            &dataset.id,
            &mut seen,
            "dataset",
            &field(&base, "id"),
            issues,
        );
        validate_name(&dataset.name, &field(&base, "name"), issues);
        if let Some(symbol) = &dataset.symbol
            && !is_valid_symbol(symbol)
        {
            issues.push(field(&base, "symbol"), INVALID_SYMBOL_MESSAGE);
        }
        if let Some(venue) = &dataset.venue
            && !is_valid_venue(venue)
        {
            issues.push(field(&base, "venue"), INVALID_VENUE_MESSAGE);
        }
        validate_timeframe(&dataset.timeframe, &field(&base, "timeframe"), issues);
        if !is_valid_relative_dataset_path(&dataset.path) {
            issues.push(
                field(&base, "path"),
                format!(
                    "must be a relative '/'-separated path of at most {MAX_DATASET_PATH_LEN} bytes without empty, '.' or '..' segments or drive/backslash characters"
                ),
            );
        }
        if let (Some(first), Some(last)) = (dataset.first_time_ms, dataset.last_time_ms)
            && first > last
        {
            issues.push(
                field(&base, "first_time_ms"),
                "first_time_ms must not be greater than last_time_ms",
            );
        }
        if let Some(source) = &dataset.source
            && !is_valid_single_line(source, MAX_TEXT_LEN)
        {
            issues.push(
                field(&base, "source"),
                format!("must be at most {MAX_TEXT_LEN} bytes and contain no control characters"),
            );
        }
        if let Some(checksum) = &dataset.checksum_sha256
            && !is_lower_hex_64(checksum)
        {
            issues.push(
                field(&base, "checksum_sha256"),
                "must be exactly 64 lowercase hexadecimal characters",
            );
        }
    }
}

fn validate_watchlists(watchlists: &[Watchlist], issues: &mut Issues) {
    if watchlists.len() > MAX_WATCHLISTS {
        issues.push(
            "watchlists",
            format!(
                "must contain at most {MAX_WATCHLISTS} watchlists, found {}",
                watchlists.len()
            ),
        );
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for (index, watchlist) in watchlists.iter().enumerate() {
        let base = index_path("watchlists", index);
        validate_unique_id(
            &watchlist.id,
            &mut seen,
            "watchlist",
            &field(&base, "id"),
            issues,
        );
        validate_name(&watchlist.name, &field(&base, "name"), issues);
        if watchlist.entries.len() > MAX_WATCHLIST_ENTRIES {
            issues.push(
                field(&base, "entries"),
                format!(
                    "must contain at most {MAX_WATCHLIST_ENTRIES} entries, found {}",
                    watchlist.entries.len()
                ),
            );
        }
        let entries_path = field(&base, "entries");
        for (entry_index, entry) in watchlist.entries.iter().enumerate() {
            validate_series_ref(entry, &index_path(&entries_path, entry_index), issues);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migration::document_from_value;
    use crate::test_support::sample_document;
    use crate::workspace::{DrawingAnchor, Theme};
    use serde_json::json;

    fn assert_issue(document: &WorkspaceDocument, expected_path: &str) -> ValidationError {
        let error = document.validate().expect_err("document must be invalid");
        assert!(
            error.has_issue_at(expected_path),
            "expected an issue at '{expected_path}', got: {error}"
        );
        error
    }

    #[test]
    fn default_document_is_valid_and_roundtrips() {
        let document = WorkspaceDocument::default();
        assert_eq!(document.schema_version, SCHEMA_VERSION);
        document.validate().expect("default document is valid");

        let value = serde_json::to_value(&document).expect("serialize default document");
        assert_eq!(value["schema_version"], json!(1));
        for key in [
            "preferences",
            "watchlists",
            "layouts",
            "active_layout",
            "studies",
            "drawings",
            "alerts",
            "datasets",
        ] {
            assert!(value.get(key).is_some(), "missing section {key}");
        }
        let restored: WorkspaceDocument =
            serde_json::from_value(value).expect("deserialize default document");
        assert_eq!(restored, document);
        assert_eq!(restored.preferences.theme, Theme::Dark);
        assert_eq!(restored.preferences.timezone, "UTC");
        assert_eq!(restored.preferences.default_timeframe, "1m");
        assert!((restored.preferences.ui_scale - 1.0).abs() < f32::EPSILON);
        assert!((restored.preferences.font_size_px - 13.0).abs() < f32::EPSILON);
        assert!(restored.preferences.show_grid);
    }

    #[test]
    fn sample_document_validates_and_roundtrips_with_stable_json_shape() {
        let document = sample_document();
        document.validate().expect("sample document is valid");

        let text = serde_json::to_string(&document).expect("serialize sample");
        let restored: WorkspaceDocument = serde_json::from_str(&text).expect("deserialize sample");
        assert_eq!(restored, document);

        let value = serde_json::to_value(&document).expect("serialize sample value");
        assert_eq!(value["schema_version"], json!(1));
        assert_eq!(
            value["watchlists"][0]["entries"][0]["symbol"],
            json!("BTCUSDT")
        );
        assert_eq!(
            value["watchlists"][0]["entries"][0]["venue"],
            json!("binance")
        );
        assert_eq!(
            value["layouts"][0]["panes"][0]["series"]["timeframe"],
            json!("1m")
        );
        assert_eq!(value["active_layout"], json!("main"));
        assert_eq!(
            value["alerts"][0]["condition"]["price_cross_above"]["price"],
            json!(70_000.0)
        );
        assert_eq!(value["studies"][0]["settings"]["length"], json!(20));
        assert_eq!(value["studies"][0]["settings"]["source"], json!("close"));
        assert_eq!(value["studies"][0]["settings"]["smooth"], json!(true));
        assert_eq!(value["studies"][0]["settings"]["scale"], json!(1.5));
        assert_eq!(value["drawings"][0]["anchors"][0]["price"], json!(42_000.5));
        assert_eq!(value["drawings"][0]["style"]["line_style"], json!("dashed"));
        assert_eq!(value["preferences"]["theme"], json!("light"));
        assert_eq!(
            value["datasets"][0]["checksum_sha256"]
                .as_str()
                .map(str::len),
            Some(64)
        );
    }

    #[test]
    fn missing_fields_fall_back_to_defaults_and_scalar_settings_keep_their_types() {
        let document = document_from_value(json!({})).expect("empty object migrates to defaults");
        assert_eq!(document, WorkspaceDocument::default());

        let document = document_from_value(json!({
            "schema_version": 1,
            "preferences": { "theme": "system" },
            "watchlists": [{ "id": "w", "name": "Watch", "entries": [{ "symbol": "BTCUSDT" }] }],
            "layouts": [{
                "id": "l",
                "name": "Layout",
                "panes": [{
                    "id": "p",
                    "series": { "symbol": "ETHUSDT" }
                }]
            }],
            "studies": [{
                "id": "s",
                "indicator_id": "sma",
                "settings": { "flag": true, "count": 5, "factor": 2.5, "mode": "fast" }
            }]
        }))
        .expect("defaults fill missing fields");
        assert_eq!(document.preferences.theme, Theme::System);
        assert_eq!(document.preferences.timezone, "UTC");
        assert_eq!(document.preferences.default_timeframe, "1m");
        assert!(!document.preferences.snap_to_ohlc);
        let entry = &document.watchlists[0].entries[0];
        assert_eq!(entry.venue, None);
        assert_eq!(entry.timeframe, "1m");
        assert_eq!(entry.dataset_id, None);
        let series = document.layouts[0].panes[0]
            .series
            .as_ref()
            .expect("pane series present");
        assert_eq!(series.symbol, "ETHUSDT");
        assert_eq!(series.timeframe, "1m");
        assert_eq!(document.layouts[0].active_pane, 0);
        let study = &document.studies[0];
        assert!(study.visible);
        assert_eq!(study.layout_id, None);
        assert_eq!(study.settings.get("flag"), Some(&SettingValue::Bool(true)));
        assert_eq!(study.settings.get("count"), Some(&SettingValue::Int(5)));
        assert_eq!(
            study.settings.get("factor"),
            Some(&SettingValue::Float(2.5))
        );
        assert_eq!(
            study.settings.get("mode"),
            Some(&SettingValue::Text("fast".into()))
        );
    }

    #[test]
    fn schema_version_mismatch_is_reported_by_direct_validation() {
        let mut document = sample_document();
        document.schema_version = 2;
        assert_issue(&document, "schema_version");
        document.schema_version = 0;
        assert_issue(&document, "schema_version");
    }

    #[test]
    fn invalid_ids_names_and_layout_structure_are_reported() {
        let mut document = sample_document();
        document.watchlists[0].id.clear();
        assert_issue(&document, "watchlists[0].id");

        let mut document = sample_document();
        document.watchlists[0].id = "bad id".into();
        assert_issue(&document, "watchlists[0].id");

        let mut document = sample_document();
        document.watchlists[0].name = "   ".into();
        assert_issue(&document, "watchlists[0].name");

        let mut document = sample_document();
        document.watchlists[1].name = "Alts\n".into();
        assert_issue(&document, "watchlists[1].name");

        let mut document = sample_document();
        document.layouts[1].id = "main".into();
        assert_issue(&document, "layouts[1].id");

        let mut document = sample_document();
        document.layouts[0].id = "-leading-dash".into();
        assert_issue(&document, "layouts[0].id");

        let mut document = sample_document();
        document.layouts[0].panes[1].id = "price".into();
        assert_issue(&document, "layouts[0].panes[1].id");

        let mut document = sample_document();
        document.layouts[0].active_pane = 2;
        assert_issue(&document, "layouts[0].active_pane");

        let mut document = sample_document();
        document.layouts[0].panes.clear();
        assert_issue(&document, "layouts[0].panes");

        let mut document = sample_document();
        document.layouts[0].name = String::new();
        assert_issue(&document, "layouts[0].name");

        let mut document = sample_document();
        document.layouts[0].panes[0].title = Some("bad\ttitle".into());
        assert_issue(&document, "layouts[0].panes[0].title");

        let mut document = sample_document();
        document.active_layout = Some("missing".into());
        assert_issue(&document, "active_layout");

        let document = WorkspaceDocument {
            active_layout: Some("main".into()),
            ..WorkspaceDocument::default()
        };
        assert_issue(&document, "active_layout");
    }

    #[test]
    fn series_references_timeframes_and_preferences_are_validated() {
        let mut document = sample_document();
        document.watchlists[0].entries[0].symbol = "BTC USDT".into();
        assert_issue(&document, "watchlists[0].entries[0].symbol");

        let mut document = sample_document();
        document.watchlists[0].entries[0].symbol = String::new();
        assert_issue(&document, "watchlists[0].entries[0].symbol");

        let mut document = sample_document();
        document.watchlists[0].entries[1].timeframe = "2x".into();
        assert_issue(&document, "watchlists[0].entries[1].timeframe");

        let mut document = sample_document();
        document.watchlists[0].entries[1].venue = Some("bin ance".into());
        assert_issue(&document, "watchlists[0].entries[1].venue");

        let mut document = sample_document();
        document.watchlists[0].entries[0].dataset_id = Some("bad id".into());
        assert_issue(&document, "watchlists[0].entries[0].dataset_id");

        let mut document = sample_document();
        document.layouts[0].panes[0]
            .series
            .as_mut()
            .expect("series")
            .timeframe = "1y".into();
        assert_issue(&document, "layouts[0].panes[0].series.timeframe");

        let mut document = sample_document();
        document.preferences.default_timeframe = "3x".into();
        assert_issue(&document, "preferences.default_timeframe");

        let mut document = sample_document();
        document.preferences.timezone = "America/New York".into();
        assert_issue(&document, "preferences.timezone");

        let mut document = sample_document();
        document.preferences.timezone.clear();
        assert_issue(&document, "preferences.timezone");

        let mut document = sample_document();
        document.preferences.recent_symbols[1] = "bad symbol".into();
        assert_issue(&document, "preferences.recent_symbols[1]");

        // Symbol characters outside the ASCII set are rejected (ids and symbols are ASCII).
        let mut document = sample_document();
        document.watchlists[0].entries[0].symbol = "BTC€USDT".into();
        assert_issue(&document, "watchlists[0].entries[0].symbol");
    }

    #[test]
    fn study_and_drawing_bindings_must_resolve() {
        let mut document = sample_document();
        document.studies[0].layout_id = Some("ghost".into());
        assert_issue(&document, "studies[0].layout_id");

        let mut document = sample_document();
        document.studies[0].pane_id = Some("ghost".into());
        assert_issue(&document, "studies[0].pane_id");

        let mut document = sample_document();
        document.studies[2].pane_id = Some("price".into());
        assert_eq!(document.studies[2].layout_id, None);
        assert_issue(&document, "studies[2].pane_id");

        let mut document = sample_document();
        document.drawings[0].layout_id = Some("ghost".into());
        assert_issue(&document, "drawings[0].layout_id");

        let mut document = sample_document();
        document.drawings[0].pane_id = Some("ghost".into());
        assert_issue(&document, "drawings[0].pane_id");

        let mut document = sample_document();
        document.drawings[1].pane_id = Some("solo".into());
        assert_issue(&document, "drawings[1].pane_id");

        // A study bound to another layout's pane is valid.
        let mut document = sample_document();
        document.studies[2].layout_id = Some("scalp".into());
        document.studies[2].pane_id = Some("solo".into());
        document.validate().expect("cross-layout binding is valid");
    }

    #[test]
    fn floating_point_values_must_be_finite_and_in_range() {
        let mut document = sample_document();
        document.preferences.ui_scale = 0.25;
        assert_issue(&document, "preferences.ui_scale");
        document.preferences.ui_scale = f32::NAN;
        assert_issue(&document, "preferences.ui_scale");
        document.preferences.ui_scale = f32::INFINITY;
        assert_issue(&document, "preferences.ui_scale");

        let mut document = sample_document();
        document.preferences.font_size_px = 100.0;
        assert_issue(&document, "preferences.font_size_px");
        document.preferences.font_size_px = f32::NEG_INFINITY;
        assert_issue(&document, "preferences.font_size_px");

        let mut document = sample_document();
        document.drawings[0].anchors[1].price = f64::NAN;
        assert_issue(&document, "drawings[0].anchors[1].price");
        document.drawings[0].anchors[1].price = f64::INFINITY;
        assert_issue(&document, "drawings[0].anchors[1].price");

        let mut document = sample_document();
        document.drawings[0].style.line_width = 0.0;
        assert_issue(&document, "drawings[0].style.line_width");
        document.drawings[0].style.line_width = f32::NAN;
        assert_issue(&document, "drawings[0].style.line_width");
        document.drawings[0].style.line_width = 64.0;
        assert_issue(&document, "drawings[0].style.line_width");

        let mut document = sample_document();
        document.alerts[0].condition = AlertCondition::PriceCrossAbove { price: f64::NAN };
        assert_issue(&document, "alerts[0].condition.price_cross_above.price");
        document.alerts[1].condition = AlertCondition::PriceCrossBelow {
            price: f64::NEG_INFINITY,
        };
        assert_issue(&document, "alerts[1].condition.price_cross_below.price");

        let mut document = sample_document();
        document.studies[0]
            .settings
            .insert("scale".into(), SettingValue::Float(f64::INFINITY));
        assert_issue(&document, "studies[0].settings.scale");
        document.studies[0]
            .settings
            .insert("scale".into(), SettingValue::Float(f64::NAN));
        assert_issue(&document, "studies[0].settings.scale");
    }

    #[test]
    fn texts_settings_and_dataset_rules_are_enforced() {
        let mut document = sample_document();
        document.drawings[0].text = Some("bad\u{0007}bell".into());
        assert_issue(&document, "drawings[0].text");

        let mut document = sample_document();
        document.drawings[0].text = Some("x".repeat(MAX_TEXT_LEN + 1));
        assert_issue(&document, "drawings[0].text");

        let mut document = sample_document();
        document.drawings[0].tool = "1bad".into();
        assert_issue(&document, "drawings[0].tool");

        let mut document = sample_document();
        document.studies[0].label = Some("  ".into());
        assert_issue(&document, "studies[0].label");

        let mut document = sample_document();
        document.studies[0].indicator_id = "bad id".into();
        assert_issue(&document, "studies[0].indicator_id");

        let mut document = sample_document();
        document.studies[0]
            .settings
            .insert("bad key".into(), SettingValue::Int(1));
        assert_issue(&document, "studies[0].settings");

        let mut document = sample_document();
        document.studies[0].settings.insert(
            "source".into(),
            SettingValue::Text("y".repeat(MAX_SETTING_STRING_LEN + 1)),
        );
        assert_issue(&document, "studies[0].settings.source");

        let mut document = sample_document();
        document.studies[0]
            .settings
            .insert("source".into(), SettingValue::Text("bad\nvalue".into()));
        assert_issue(&document, "studies[0].settings.source");

        let mut document = sample_document();
        document.alerts[0].note = Some("bad\u{0000}".into());
        assert_issue(&document, "alerts[0].note");

        let mut document = sample_document();
        document.alerts[0].name = String::new();
        assert_issue(&document, "alerts[0].name");

        let mut document = sample_document();
        document.alerts[0].series.symbol = "bad symbol".into();
        assert_issue(&document, "alerts[0].series.symbol");

        for bad_path in [
            "../escape.ochb",
            "/absolute.ochb",
            "datasets\\win.ochb",
            "C:/drive.ochb",
            "datasets//double.ochb",
            "datasets/./dot.ochb",
            "datasets/",
            "",
        ] {
            let mut document = sample_document();
            document.datasets[0].path = bad_path.into();
            assert_issue(&document, "datasets[0].path");
        }

        let mut document = sample_document();
        document.datasets[0].checksum_sha256 = Some("ABCDEF".into());
        assert_issue(&document, "datasets[0].checksum_sha256");
        document.datasets[0].checksum_sha256 = Some("A".repeat(64));
        assert_issue(&document, "datasets[0].checksum_sha256");

        let mut document = sample_document();
        document.datasets[0].first_time_ms = Some(2_000);
        document.datasets[0].last_time_ms = Some(1_000);
        assert_issue(&document, "datasets[0].first_time_ms");

        let mut document = sample_document();
        document.datasets[0].symbol = Some("bad symbol".into());
        document.datasets[0].venue = Some("bad venue".into());
        document.datasets[0].timeframe = "9x".into();
        document.datasets[0].source = Some("line\nbreak".into());
        let error = document.validate().expect_err("dataset issues");
        for path in [
            "datasets[0].symbol",
            "datasets[0].venue",
            "datasets[0].timeframe",
            "datasets[0].source",
        ] {
            assert!(error.has_issue_at(path), "missing issue at {path}: {error}");
        }

        let mut document = sample_document();
        document.datasets[0].name = "   ".into();
        assert_issue(&document, "datasets[0].name");
    }

    #[test]
    fn duplicate_ids_are_reported_in_every_collection() {
        let mut document = sample_document();
        document.watchlists[1].id = "majors".into();
        assert_issue(&document, "watchlists[1].id");

        let mut document = sample_document();
        document.studies[1].id = "study-sma".into();
        assert_issue(&document, "studies[1].id");

        let mut document = sample_document();
        document.drawings[1].id = "drawing-trend".into();
        assert_issue(&document, "drawings[1].id");

        let mut document = sample_document();
        document.alerts[1].id = "alert-above".into();
        assert_issue(&document, "alerts[1].id");

        let mut document = sample_document();
        let mut duplicate = document.datasets[0].clone();
        duplicate.name = "Copy".into();
        document.datasets.push(duplicate);
        assert_issue(&document, "datasets[1].id");
    }

    #[test]
    fn empty_ids_are_reported_for_each_offending_item() {
        let mut document = sample_document();
        document.watchlists[0].id = String::new();
        document.watchlists[1].id = String::new();
        let error = document.validate().expect_err("empty ids are invalid");
        assert!(error.has_issue_at("watchlists[0].id"));
        assert!(error.has_issue_at("watchlists[1].id"));
        assert_eq!(error.issues().len(), 2);
    }

    #[test]
    fn collection_caps_are_enforced() {
        // Watchlists cap.
        let mut document = WorkspaceDocument::default();
        for index in 0..=MAX_WATCHLISTS {
            document.watchlists.push(Watchlist {
                id: format!("w{index}"),
                name: format!("Watchlist {index}"),
                entries: Vec::new(),
            });
        }
        assert_issue(&document, "watchlists");

        // Watchlist entries cap.
        let mut document = sample_document();
        let entry = document.watchlists[0].entries[0].clone();
        document.watchlists[0].entries = vec![entry; MAX_WATCHLIST_ENTRIES + 1];
        assert_issue(&document, "watchlists[0].entries");

        // Layouts cap.
        let mut document = sample_document();
        let layout = document.layouts[1].clone();
        document.layouts.clear();
        for index in 0..=MAX_LAYOUTS {
            let mut copy = layout.clone();
            copy.id = format!("l{index}");
            document.layouts.push(copy);
        }
        assert_issue(&document, "layouts");

        // Panes per layout cap.
        let mut document = WorkspaceDocument::default();
        let panes: Vec<Pane> = (0..=MAX_PANES_PER_LAYOUT)
            .map(|index| Pane {
                id: format!("p{index}"),
                title: None,
                series: None,
            })
            .collect();
        document.layouts.push(Layout {
            id: "big".into(),
            name: "Big".into(),
            active_pane: 0,
            panes,
        });
        assert_issue(&document, "layouts[0].panes");

        // Studies cap.
        let mut document = sample_document();
        let study = document.studies[2].clone();
        document.studies.clear();
        for index in 0..=MAX_STUDIES {
            let mut copy = study.clone();
            copy.id = format!("s{index}");
            document.studies.push(copy);
        }
        assert_issue(&document, "studies");

        // Study settings cap.
        let mut document = sample_document();
        document.studies[2].settings.clear();
        for index in 0..=MAX_SETTINGS_PER_STUDY {
            document.studies[2]
                .settings
                .insert(format!("key{index}"), SettingValue::Int(index as i64));
        }
        assert_issue(&document, "studies[2].settings");

        // Recent symbols cap.
        let mut document = sample_document();
        document.preferences.recent_symbols = vec!["BTCUSDT".into(); MAX_RECENT_SYMBOLS + 1];
        assert_issue(&document, "preferences.recent_symbols");

        // Drawings and anchors caps.
        let mut document = sample_document();
        document.drawings[1].anchors = vec![DrawingAnchor::default(); MAX_DRAWING_ANCHORS + 1];
        assert_issue(&document, "drawings[1].anchors");

        let mut document = sample_document();
        let drawing = document.drawings[1].clone();
        document.drawings.clear();
        for index in 0..=MAX_DRAWINGS {
            let mut copy = drawing.clone();
            copy.id = format!("d{index}");
            document.drawings.push(copy);
        }
        assert_issue(&document, "drawings");

        // Alerts cap.
        let mut document = sample_document();
        let alert = document.alerts[0].clone();
        document.alerts.clear();
        for index in 0..=MAX_ALERTS {
            let mut copy = alert.clone();
            copy.id = format!("a{index}");
            document.alerts.push(copy);
        }
        assert_issue(&document, "alerts");

        // Datasets cap.
        let mut document = sample_document();
        let dataset = document.datasets[0].clone();
        document.datasets.clear();
        for index in 0..=MAX_DATASETS {
            let mut copy = dataset.clone();
            copy.id = format!("ds{index}");
            document.datasets.push(copy);
        }
        assert_issue(&document, "datasets");
    }

    #[test]
    fn validation_collects_multiple_issues_but_stays_bounded() {
        let mut document = sample_document();
        document.preferences.timezone.clear();
        document.active_layout = Some("ghost".into());
        document.alerts[0].name.clear();
        let error = document.validate().expect_err("multiple issues");
        assert!(error.issues().len() >= 3);
        assert!(error.has_issue_at("preferences.timezone"));
        assert!(error.has_issue_at("active_layout"));
        assert!(error.has_issue_at("alerts[0].name"));
        let rendered = error.to_string();
        assert!(rendered.starts_with("workspace validation failed: "));

        let mut document = WorkspaceDocument::default();
        document.watchlists.push(Watchlist {
            id: "big".into(),
            name: "Big".into(),
            entries: (0..200)
                .map(|_| SeriesRef {
                    symbol: "bad symbol".into(),
                    ..SeriesRef::default()
                })
                .collect(),
        });
        let error = document.validate().expect_err("bounded issue list");
        assert_eq!(error.issues().len(), MAX_REPORTED_ISSUES);
        assert!(error.to_string().contains("further issues omitted"));
    }

    #[test]
    fn issue_messages_bound_untrusted_string_previews() {
        let mut document = sample_document();
        let long_layout = "x".repeat(500);
        document.studies[2].layout_id = Some(long_layout);
        let error = assert_issue(&document, "studies[2].layout_id");
        let message = &error.issues()[0].message;
        assert!(message.len() < 140, "message should be bounded: {message}");
        assert!(message.contains("..."));
    }
}
