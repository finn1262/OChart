# Workspace storage (`ochart-storage`)

Status: implemented (issue #21, M3). This document describes the versioned workspace document, its
on-disk formats, durability and recovery guarantees, migrations, export/import and the hashing
primitives in `crates/ochart-storage`. The crate uses the standard library, `serde`/`serde_json`
for JSON and `ochart-core` for timeframe validation only; it contains no unsafe code, no OS-specific
calls beyond portable filesystem operations and no network or UI logic.

## Module map

| Module | Contents |
|---|---|
| `crypto` | Pure-Rust SHA-256 (FIPS 180-4), HMAC-SHA-256 (RFC 2104 / RFC 4231), lowercase hex encoding, constant-time byte comparison |
| `workspace` | Public serde structs of workspace schema v1, defaults, limits and helper constructors |
| `validate` (private) | `WorkspaceDocument::validate` and character/range/reference validators |
| `migration` | `Migration`, `MigrationRegistry`, `detect_schema_version`, `document_from_value`, `document_from_slice` and the built-in v0 -> v1 step |
| `store` | `WorkspaceStore`, `StoreOptions`, `RecoveryReport`: journal, snapshots, backup rotation, recovery, quarantine |
| `transfer` | `export_workspace*`, `import_workspace*`, `import_into_document`, `merge_documents`, `ImportMode` |
| `error` | `StorageError`, `ValidationError`, `ValidationIssue` (public module, re-exported at the crate root) |
| `fsutil` (private) | Synced writes, atomic temp+rename replacement, temp path naming |

## Workspace document schema v1

`WorkspaceDocument` is a plain public serde type: the application mutates its fields directly and
saves it through `WorkspaceStore::save_document`. All structs carry container-level
`#[serde(default)]`, so fields missing from JSON are filled from the type's `Default`
implementation. `WorkspaceDocument::default()` is a valid, empty schema-v1 workspace.

| Section | Type | Purpose |
|---|---|---|
| `schema_version` | `u32` (default `1`) | Schema version; must equal `SCHEMA_VERSION` (1) once loaded or saved |
| `preferences` | `Preferences` | Theme, display timezone, grid/crosshair/snap toggles, default timeframe, UI scale, font size, recent symbols |
| `watchlists` | `Vec<Watchlist>` | Named lists of `SeriesRef` entries |
| `layouts` | `Vec<Layout>` | Chart layouts, each with `active_pane` and 1..=32 `Pane` objects |
| `active_layout` | `Option<String>` | Layout shown on startup; must reference an existing layout |
| `studies` | `Vec<StudyInstance>` | Indicator instances with `indicator_id`, optional `layout_id`/`pane_id`, `visible` (default true) and scalar `settings` |
| `drawings` | `Vec<Drawing>` | Data-space drawings: tool, layout/pane binding, optional `venue`+`symbol` series binding, `anchors` (`time_ms` + `price`), style (colour, fill, line width/style, labels, opacity, fill alpha, font size), optional text, visibility/lock |
| `alerts` | `Vec<AlertRecord>` | Bar-close price-cross rule definitions (series, condition, enabled/once, note) |
| `datasets` | `Vec<DatasetRecord>` | Metadata of imported datasets: relative `.ochb` path, timeframe, bar count, time bounds, checksum |

Key schema decisions:

- **Defaults**: `Theme::Dark`, timezone `UTC`, grid and crosshair on, snap off, default timeframe
  `1m`, `ui_scale` 1.0, `font_size_px` 13.0; `SeriesRef.timeframe` defaults to `1m`; studies and
  drawings default to visible; alerts default to enabled and repeating (`once = false`);
  drawing style defaults to RGBA `[59, 130, 246, 255]`, `fill: None`, width 1.5,
  `line_style: Solid`, `show_labels: false`, `stroke_alpha: 255`, `fill_alpha: 46` and
  `font_size_px: 12.0`; a drawing's optional `venue` and `symbol` default to `None`. Because
  every field has a serde default, records written before #68 (without `venue`, `symbol`,
  `stroke_alpha`, `fill_alpha` or `font_size_px`) still load with those defaults and unbound
  records match any symbol (the app maps `show_labels` to true for legacy unbound records
  because the pre-#68 renderer always showed labels; bound records round-trip the stored flag).
- **Setting values**: `SettingValue` is an untagged enum of `Bool`, `Int`, `Float` and `Text`,
  matching the indicator input value model.
- **Data-space drawings**: anchors store UTC epoch milliseconds and price, never pixel
  coordinates, so drawings survive zoom, pan, resize and DPI changes. `venue` and `symbol`
  are optional additive series bindings used by the app to store drawings per symbol (legacy
  `None` records are unbound); tool ids are `trend_line`, `ray`, `horizontal_line`,
  `vertical_line`, `rectangle`, `fibonacci`, `text`, `measure`, `circle`, `path`,
  `brush`, `long_position` and `short_position`. For filled tools the app also mirrors
  `fill_alpha` into the legacy `fill: Some([r, g, b, fill_alpha])` slot; when both exist the
  `fill[3]` alpha wins on load.
- **Hard references** (validated, must resolve): `active_layout` -> layouts; study/drawing
  `layout_id` -> layouts; `pane_id` -> panes of that layout and requires `layout_id`.
- **Soft references** (validated as identifiers only): `SeriesRef.dataset_id`. If a dataset was
  removed the chart falls back to the venue or demo source instead of rejecting the workspace.
- **Alert secrets**: alert records hold rule definitions only. Webhook endpoints, secrets,
  delivery logs and dedupe state belong to `ochart-alerts` and are never written into the workspace
  document. Bar data lives in `.ochb` files; `DatasetRecord.path` points at one with a safe
  relative, `/`-separated path.
- **Time**: stored timestamps are UTC epoch milliseconds. `preferences.timezone` is a view-only
  IANA name.

- **Drawing parameters:** `Drawing.params: BTreeMap<String, String>` (schema v1, default empty)
  stores optional forward-compatible geometry parameters (Fibonacci levels, Gann increment,
  option strike, icon glyph, table rows/columns). Legacy records without `params` load with an
  empty map; keys follow `is_valid_setting_key`, values follow `is_valid_free_text` within
  `MAX_SETTING_STRING_LEN`, and maps are capped at `MAX_SETTINGS_PER_STUDY` entries. All
  anchors remain UTC ms + price; pixels are never persisted.

### Validation rules and limits

`WorkspaceDocument::validate()` collects up to `MAX_REPORTED_ISSUES` (64) issues with JSON-style
paths such as `watchlists[0].entries[2].timeframe` and returns `ValidationError`. Untrusted
strings in messages are truncated to a 40-character preview.

| Rule | Limit / format |
|---|---|
| Identifiers (watchlists, layouts, panes, studies, drawings, alerts, datasets, indicator ids, dataset refs) | 1-64 bytes, first char ASCII alphanumeric, rest ASCII alphanumeric or `- _ . :`; unique within the collection (pane ids unique within a layout) |
| Drawing tool ids | 1-64 bytes, first char ASCII letter, rest ASCII alphanumeric or `_ - .` |
| Setting keys | 1-64 bytes, first char ASCII alphanumeric, rest ASCII alphanumeric or `_ - .` |
| Names (watchlist, layout, pane title, study label, alert, dataset) | non-empty after trim, <= 128 bytes, no control characters |
| Symbols | 1-64 bytes, first char ASCII alphanumeric, rest ASCII alphanumeric or `- _ . / ^ :` |
| Venues | 1-32 bytes, first char ASCII alphanumeric, rest ASCII alphanumeric or `- _ .` |
| Timezones | 1-64 bytes, ASCII alphanumeric or `/ _ - +` |
| Timeframes | one of `1m 5m 15m 30m 1h 4h 1d 1w` (parsed with `ochart_core::Timeframe`) |
| Free text (drawing text, alert note) | <= 512 bytes, no control characters other than `\n` and `\t` |
| Dataset source | <= 512 bytes, single line (no control characters) |
| Dataset path | <= 256 bytes, relative `/`-separated, segments 1+ chars of ASCII alphanumeric or `- _ .`, no empty / `.` / `..` segments, no leading `/`, no backslash, colon or drive |
| Dataset checksum | exactly 64 lowercase hex characters when present; `first_time_ms <= last_time_ms` when both set |
| Floats | `ui_scale` finite in 0.5..=4.0; `font_size_px` finite in 8.0..=48.0 (including drawing `style.font_size_px`); drawing `line_width` finite in 0.25..=32.0; every anchor price, alert price and `SettingValue::Float` finite |
| Drawing series binding | optional `venue` (1-32 bytes, venue format) and `symbol` (1-64 bytes, symbol format); either or both may be `None` for legacy unbound records |
| String settings | <= 256 bytes, no control characters |
| Layouts | 1..=32 panes; `active_pane < panes.len()` |
| Collection caps | watchlists 128, watchlist entries 1000, layouts 64, studies 512, settings per study 128, drawings 20 000, anchors per drawing 64, alerts 1000, datasets 1000, recent symbols 50 |
| Document size | compact JSON <= `MAX_DOCUMENT_BYTES` (16 MiB) by default |

Validation runs before every journal append, snapshot, export, import and after every migration
and recovery decode. Inputs are never indexed unchecked and no untrusted file can cause a panic.

## On-disk layout

`ochart-storage` is platform-agnostic: the caller picks the workspace directory (the app uses
`%LOCALAPPDATA%\OChart\workspace`, resolved by `ochart-platform-windows::app_data_dir` and
persisted by the background persistence worker). A workspace directory contains:

| File | Meaning |
|---|---|
| `workspace.json` | Current snapshot: checksummed envelope around the document |
| `workspace.json.bak` | Previous good snapshot, rotated on every snapshot |
| `journal.jsonl` | Append-only JSON Lines journal of complete saved documents since the snapshot |
| `workspace.corrupt.<n>.json` | Preserved corrupt files: quarantined snapshot/backup files and copies of the pre-repair `journal.jsonl` when a repair discards corrupt records or unread tail bytes (never deleted automatically) |
| `workspace.json.tmp`, `workspace.json.bak.tmp`, `journal.jsonl.tmp` | Temporary files that may exist after a crash; removed on open with a warning |

### Envelopes and checksums

Snapshot (`workspace.json` / `.bak`), one JSON object on one line:

```json
{"format_version":1,"journal_sequence":7,"checksum":"<sha256 hex>","document":{ ... }}
```

Journal record (`journal.jsonl`), one JSON object per line:

```json
{"format_version":1,"sequence":8,"checksum":"<sha256 hex>","document":{ ... }}
```

`checksum` is the lowercase SHA-256 of the canonical compact serialization of `document` as
re-serialized from the parsed JSON value (deterministic key order). `document` may be an older
schema version (for example v0); the checksum is verified over the stored value before migration.
Every journal record is self-contained (the complete document), so any single record reconstructs
the state and a corrupt record never invalidates later records.

### Saving and durability

`WorkspaceStore::save_document`:

1. validates the document, serializes it to canonical JSON, checks size caps and computes the
   SHA-256 checksum;
2. appends one record line to `journal.jsonl` (opened in append mode) and calls `sync_all`;
3. only after the journal write succeeds does it update the in-memory document and sequence;
4. if the journal now exceeds `StoreOptions::auto_snapshot_bytes` (default 4 MiB; 0 disables) it
   takes a snapshot automatically.

If the append fails, the journal is truncated back to its previous length and the in-memory
document is unchanged. If even that repair fails, the store refuses further appends with
`StorageError::AppendDisabled` until it is reopened.

If the journal append succeeds but the automatic snapshot in step 4 fails, `save_document`
returns that snapshot error even though the document is already durably journaled and is now the
store's current document. Callers must not treat that error as "not saved".

`WorkspaceStore::snapshot`:

1. validates the current document and serializes it with `journal_sequence` = last journal
   sequence reflected by the store;
2. writes `workspace.json.tmp` and calls `sync_all`;
3. if `workspace.json` exists, copies it to `workspace.json.bak.tmp`, syncs the copy, then renames
   it over `workspace.json.bak` (the current snapshot stays in place during this step);
4. renames `workspace.json.tmp` over `workspace.json` (atomic replace);
5. atomically replaces `journal.jsonl` with an empty file.

Journal records with `sequence <= snapshot.journal_sequence` are stale: a crash between steps 4
and 5 leaves them in the journal and recovery simply ignores and removes them.

Limitations: Windows standard-library file APIs do not expose a directory `fsync`; file data is
synced with `sync_all` and renames use atomic replacement semantics (`MoveFileExW` with
`MOVEFILE_REPLACE_EXISTING`). The store assumes one process owns a workspace directory at a time
(there is no cross-process lock file).

## Recovery

`WorkspaceStore::open(dir)` (or `open_with_options`) creates the directory if needed and:

1. loads both snapshot candidates without modifying any file: `workspace.json` is verified
   (envelope JSON, `format_version` must be 1, checksum, schema version, migration,
   deserialization and validation); if it is not usable, `workspace.json.bak` is verified the
   same way. A file from a newer build aborts the open here, before anything is quarantined or
   cleaned up;
2. quarantines corrupt snapshot/backup files in examination order (snapshot first, then backup):
   each corrupt file is renamed to the next free `workspace.corrupt.<n>.json` slot (n = 1, 2, ...)
   with a warning and recorded in `quarantined_files`; it is never deleted. A valid backup
   becomes the base document and sets `recovered_from_backup`;
3. removes leftover `*.tmp` files, adding a warning for each;
4. replays `journal.jsonl` if present, reading at most `StoreOptions::journal_read_limit_bytes`
   (default 64 MiB) from the start and processing each complete line in order:
   - verifies envelope JSON, `format_version`, checksum, schema version, migration, deserialization
     and validation (a future schema or format version aborts the open without touching the
     journal);
   - records with `sequence <= snapshot.journal_sequence` are stale and dropped silently;
   - valid records replace the working document; records without a trailing newline are accepted
     when the JSON is complete and the journal is rewritten with a newline;
   - corrupt, oversized or out-of-order records (in the middle or at the tail) are discarded and
     counted in `discarded_journal_records` while later valid records still apply; a bad trailing
     record, or a journal read cut short by the read limit, also sets `discarded_journal_tail`;
   - all discard events are coalesced into one bounded summary warning naming the count and the
     first discarded line and reason; the remaining events are counted in `warnings_omitted`;
   - when anything was stale, read-capped or missing its newline, or records were discarded,
     `journal.jsonl` is rewritten atomically to contain only the applied valid records so future
     appends stay well-formed. When records were discarded or the read limit dropped an unread
     tail, the full pre-repair journal is first copied (and synced) into the next
     `workspace.corrupt.<n>.json` slot with a warning and recorded in `quarantined_files`;
5. if no snapshot, backup or valid journal record exists, starts from
   `WorkspaceDocument::default()` and sets `fresh_start`. A workspace with only a valid journal
   (normal before the first snapshot) replays cleanly without warnings.

Warnings are bounded on untrusted input: `warnings` holds at most `MAX_RECOVERY_WARNINGS` (64)
entries of at most `MAX_RECOVERY_WARNING_BYTES` (512) bytes each; untrusted error details are cut
to a 160-byte preview before they are embedded, repeated journal discard events become one
coalesced summary, and every warning event that is not stored individually is counted in
`warnings_omitted`. A journal made of millions of corrupt lines therefore yields a handful of
bounded strings, one exact `discarded_journal_records` count and one quarantine copy.

Files from a newer build (`schema_version > 1` in a snapshot or journal record, or envelope
`format_version != 1`) cause `StorageError::UnsupportedSchemaVersion` or
`UnsupportedFormatVersion`. The newer-version file is never rewritten or quarantined; a
future-version snapshot or backup aborts the open before any quarantine or temp cleanup runs, and
a future-version journal record aborts it before the journal is repaired.

### RecoveryReport

```rust
pub struct RecoveryReport {
    pub recovered_from_backup: bool,
    pub discarded_journal_tail: bool,
    pub discarded_journal_records: usize,
    pub quarantined_files: Vec<PathBuf>,
    pub warnings: Vec<String>,
    pub warnings_omitted: usize,
    pub fresh_start: bool,
}
```

`RecoveryReport::is_clean()` is true when nothing had to be repaired, quarantined or discarded
(no flags, no discarded records, no quarantine files, no warnings, no omitted warnings). It
intentionally ignores `fresh_start`: a clean first launch is clean. The UI shows a visible
recovery notice whenever `!report.is_clean()`, listing `warnings` (plus an "and N more"
line when `warnings_omitted > 0`) and any `quarantined_files`.

`warnings_omitted` counts warning events not stored individually: warnings suppressed after
`warnings` reached `MAX_RECOVERY_WARNINGS`, plus repeated journal discard events folded into the
single coalesced summary warning (for 100 000 corrupt journal lines: one summary warning and
`warnings_omitted == 99 999`). `quarantined_files` lists quarantined snapshot/backup files and
quarantined pre-repair journal copies in the order they were written under
`workspace.corrupt.<n>.json`.

### Crash injection coverage

Unit tests simulate a crash at every point by executing the real step functions and dropping the
store without cleanup:

- journal append: nothing appended, partial record, complete JSON without newline, durable record,
  complete record followed by a partial next record;
- snapshot: before temp, partial temp, complete temp, partial backup temp, complete backup temp,
  backup rotated, snapshot promoted (journal still holds stale records), journal cleared;
- first snapshot (no previous snapshot/backup) at the same points;
- leftover temp files, torn/corrupt/out-of-order/checksum-mismatched journal records, capped
  journal reads, corrupt snapshots with and without backup, all files corrupt, quarantine numbering
  and future versions;
- bounded recovery output on hostile input: journals with 100 000 corrupt lines, 50 000-byte
  JSON error fragments, multibyte warning truncation, the warning cap and `warnings_omitted`
  counter, and quarantine copies of corrupt/read-capped journals verified byte for byte.

In every snapshot crash case recovery yields exactly the latest acknowledged document.

## Migrations

`MigrationRegistry::builtin()` migrates to `SCHEMA_VERSION` (1). A migration is a pure function
`fn(Value) -> Result<Value, String>` registered for `from -> from + 1`. `register` rejects jumps
larger than one version and duplicate source versions; `migrate` reads the version
(`detect_schema_version`: missing or `null` = v0, otherwise a non-negative integer fitting
`u32`), rejects versions newer than the registry's latest version, applies registered steps in
order and writes `schema_version` after each step. Step failures, gaps and non-object step
results are reported as `MigrationError`.

### v0 draft -> v1

The v0 draft workspace had no `schema_version` (or `0`), stored watchlist symbols as bare strings
and a single `layout` object instead of `layouts`:

```json
{
  "preferences": { "theme": "light" },
  "watchlists": [{ "id": "majors", "name": "Majors", "symbols": ["BTCUSDT", "ETHUSDT"] }],
  "layout": { "id": "classic", "name": "Classic", "symbol": "BTCUSDT", "timeframe": "15m", "panes": 2 }
}
```

The v0 -> v1 step:

- converts each watchlist `symbols` string into a v1 entry
  `{ "symbol": ..., "venue": null, "timeframe": "1m", "dataset_id": null }`;
- converts `layout` into one v1 layout: pane 1 (`pane-1`) receives the series when `symbol` is
  present, panes 2..n (`pane-2`, ...) start empty; missing `name` becomes `Default`, missing
  `timeframe` becomes `1m`, `panes` defaults to 1 and 0 becomes 1; more than 32 panes is a step
  failure; `schema_version` becomes 1; a missing/null `active_layout` becomes the converted
  layout's id;
- leaves preferences, studies, drawings, alerts and datasets as-is (v1 defaults fill missing
  fields); unknown fields are ignored;
- fails with a step error when a v0 document already contains `layouts`, has malformed watchlists
  or layout fields, or a non-object root.

The same migration runs for exports, snapshots and journal records, so a workspace written by an
older build opens and is rewritten at v1 on the next save/snapshot.

## Export and import

Exports are plain, pretty-printed workspace documents at the current schema version (never the
checksummed envelope), with a trailing newline. `export_workspace` writes atomically with a
sibling `.tmp` file plus rename. `import_workspace` / `import_workspace_from_bytes` read at most
`MAX_IMPORT_FILE_BYTES` (32 MiB; the file length is checked before reading), parse JSON, migrate,
deserialize, validate and require the compact document to fit 16 MiB. The same JSON text can be
loaded with `document_from_slice` / `document_from_value`.

`import_into_document(current, imported, mode)` and `WorkspaceStore::import(imported, mode)`
support two modes:

- **Replace**: the imported document replaces the workspace (imported preferences and active
  layout included).
- **Merge**: the existing workspace stays intact and imported content is added:
  - exact duplicates (same id and same content after reference remapping) are skipped;
  - imported items whose id already exists with different content receive a deterministic fresh
    id: `<id>-imported`, `<id>-imported-2`, ... (truncated so ids stay within 64 bytes and valid);
  - datasets are merged first; imported `SeriesRef.dataset_id` values are remapped to the merged
    dataset ids;
  - imported layouts keep their pane ids; imported studies and drawings have `layout_id` remapped
    to the merged layout id;
  - imported watchlists, layouts, studies, drawings and alerts are appended in that order;
  - existing preferences and the existing `active_layout` are kept; the imported active layout is
    adopted only when the current workspace has none (using its remapped id);
  - the merged document is validated before it is returned or saved.

## Crypto primitives

`ochart_storage::crypto` implements SHA-256, HMAC-SHA-256, lowercase hex encoding and
constant-time comparison without external crates. Tests cover the FIPS 180-4 vectors (empty,
`abc`, the 448-bit two-block message, one million `a`), padding boundaries at 55/56/57/63/64/65/
119/120/128 bytes, multi-block inputs, RFC 4231 HMAC test cases 1-7 and SHA-256 block-size key
boundaries, using expected digests generated independently with .NET cryptography. The storage
layer uses SHA-256 for envelope checksums and `ochart-alerts` reuses HMAC-SHA-256 for webhook
signing.

## Deviations and known limits

- Standard-library Windows file APIs have no directory `fsync`; durability relies on syncing file
  contents and atomic renames.
- The journal stores full documents (self-contained JSONL records) rather than deltas; automatic
  snapshots keep it bounded in normal operation, and recovery caps the bytes read.
- There is no cross-process workspace lock; one process should own a workspace directory.
- The store writes `workspace.corrupt.<n>.json` quarantine files without an origin suffix;
  numbering follows the order files were examined (snapshot, then backup, then the pre-repair
  journal copy). The journal copy is raw JSONL (not a snapshot envelope) and is written before
  the journal is repaired; quarantine files are never deleted automatically.
- `document_from_slice` / `document_from_value` are low-level helpers without an input size cap;
  untrusted bytes should go through `import_workspace_from_bytes` or `WorkspaceStore::open`,
  which enforce the size caps before reading and parsing.
- Schema v1 stores alert rule definitions only; webhook secrets, delivery logs and dedupe state
  are owned by `ochart-alerts`.
- `ochart-core` is used only to validate timeframe codes; the stored representation stays a plain
  string so the JSON schema does not depend on enum layout. Validated codes are the eight time
  timeframes plus canonical tick codes `<N>T` (1..=1,000,000 trades per bar, issue #72), so tick
  panes round-trip through workspace save/load and reject malformed tick codes cleanly.
- Dependencies and licensing: `ochart-core`, `serde` 1.0.230 (derive) and `serde_json` 1.0.157.
  Enabling `serde/derive` pulls `serde_derive -> proc-macro2/quote/syn -> unicode-ident` at build
  time only (not linked into the product binary). `unicode-ident` is licensed
  `(MIT OR Apache-2.0) AND Unicode-3.0`, so `deny.toml` carries a narrow per-crate exception
  `{ crate = "unicode-ident", allow = ["Unicode-3.0"] }`; the lead accepted it as a narrow
  build-time transitive exception of the approved serde crate (recorded in ADR 0001 / the
  decision log).
