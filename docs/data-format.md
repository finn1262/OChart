# OChart data formats (`ochart-data`)

This document describes the on-disk formats and import rules implemented by `crates/ochart-data`.
All multi-byte integers are little-endian. Timestamps are UTC epoch milliseconds representing bar
open time.

## 1. `.ochb` columnar bar file (format version 1)

An `.ochb` file stores closed bars as a fixed 64-byte file header followed by one or more
self-describing segments. Segments are append-only and independently checksummed, and rows inside
each segment are stored column-wise so a reader can slice typed arrays without per-row decoding.

### 1.1 File header (64 bytes)

| Offset | Size | Field | Value |
|---|---|---|---|
| 0 | 8 | magic | ASCII `OCHARTDB` |
| 8 | 2 | format version | `1` (`OCHB_FORMAT_VERSION`) |
| 10 | 2 | header length | `64` |
| 12 | 4 | flags | `0` (reserved; non-zero is rejected) |
| 16 | 44 | reserved | all zero |
| 60 | 4 | header CRC-32 | IEEE CRC-32 over bytes 0..60 |

A file consisting only of the header is a valid, empty dataset.

### 1.2 Segment

Each segment is `48 + payload_len + 16` bytes.

**Segment header (48 bytes)**

| Offset | Size | Field | Value |
|---|---|---|---|
| 0 | 4 | magic | ASCII `SEG1` |
| 4 | 4 | flags | `0` (reserved) |
| 8 | 4 | row count | `1..=65536` (`MAX_ROWS_PER_SEGMENT`) |
| 12 | 2 | column count | `7` |
| 14 | 2 | reserved | `0` |
| 16 | 8 | first time | open time of row 0 (`i64`) |
| 24 | 8 | last time | open time of the last row (`i64`) |
| 32 | 8 | payload length | bytes, exactly `row_count * 49` |
| 40 | 4 | payload CRC-32 | IEEE CRC-32 over the payload block |
| 44 | 4 | header CRC-32 | IEEE CRC-32 over header bytes 0..44 |

**Payload block (columnar, `row_count * 49` bytes)**

Columns are contiguous and in this order, with no padding:

| Column | Type | Bytes |
|---|---|---|
| time | `i64` LE | `8 * row_count` |
| open | `f64` LE (IEEE-754) | `8 * row_count` |
| high | `f64` LE | `8 * row_count` |
| low | `f64` LE | `8 * row_count` |
| close | `f64` LE | `8 * row_count` |
| volume | `f64` LE | `8 * row_count` |
| flags | `u8` | `row_count` |

`flags` bit 0 (`0x01`) marks a closed bar and is always set for version 1; any other value or
reserved bit is rejected when reading.

**Segment footer (16 bytes)**

| Offset | Size | Field | Value |
|---|---|---|---|
| 0 | 4 | magic | ASCII `END1` |
| 4 | 8 | segment length | `48 + payload_len + 16` |
| 12 | 4 | footer CRC-32 | IEEE CRC-32 over footer bytes 0..12 |

### 1.3 Validation and limits

Readers treat `.ochb` files as untrusted input and reject the first problem found:

- magic, format version, header length, flags, reserved bytes and CRC-32 of the file header;
- segment magic, flags, column count, reserved bytes, row-count range, declared payload length,
  header CRC-32, payload CRC-32 and footer magic/length/CRC-32;
- truncation at any byte offset (the file must end exactly on a segment boundary);
- every decoded row: flags byte, finite OHLCV values, non-negative volume and consistent
  high/low range (the same invariants as `ClosedBar`);
- strictly ascending timestamps within and across segments, plus agreement of each segment's
  first/last time header fields with its decoded rows.

Explicit limits: `MAX_ROWS_PER_SEGMENT = 65_536`, `MAX_TOTAL_ROWS = 10_000_000`,
`MAX_SEGMENTS = 1_000_000`, `MAX_FILE_BYTES = 512 MiB`.

### 1.4 Writer behaviour

- `OchbWriter::create(path)` writes the file header and truncates any existing file.
- `OchbWriter::append_segment(&[ClosedBar])` validates that timestamps are strictly ascending and
  newer than every bar already written, then splits the slice into segments of at most
  `MAX_ROWS_PER_SEGMENT` rows. Each segment is written header, payload, footer in one pass.
- `OchbWriter::finish()` flushes and syncs the file.
- `OchbWriter::open_append(path)` fully validates an existing file, then positions the writer at
  its end so more segments can be appended without rewriting earlier data.
- `write_ochb(path, &[ClosedBar])` normalizes the input first (sort by open time, duplicate
  timestamps keep the latest occurrence) and writes a fresh file.
- `read_ochb(path)` validates the whole file and returns all bars in file order.

## 2. Imported dataset layout

`save_imported_dataset(dir, name, &bars)` stores a dataset as two files in `dir`:

- `<name>.ochb` — normalized closed bars (see section 1);
- `<name>.meta.json` — metadata sidecar:

```json
{
  "schema_version": 1,
  "name": "btc-1m",
  "format": "ochb",
  "format_version": 1,
  "bar_count": 100000,
  "first_time": 1700000000000,
  "last_time": 1700059999000
}
```

Dataset names are restricted to safe file stems: 1–64 bytes of ASCII letters, digits, `_`,
`-` and `.`, starting and ending with a letter or digit, and never starting with a reserved
Windows device name (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`, case-insensitive).
The device check applies to the component before the first dot, so names such as `CON.x`,
`NUL.1m` or `COM1.btc` (which Windows would resolve to the device even as `CON.x.ochb`) are
rejected, while `conx` or `a.con` are accepted. Both files are written to temporary names and
atomically renamed into place (bar file first, metadata second). `load_dataset` validates the
metadata schema and checks that the bar count and time range match the `.ochb` file.

## 3. CSV and JSON import

### 3.1 CSV

- Delimiter is detected from the first record: comma, semicolon or tab (whichever occurs most
  often outside quotes; comma by default).
- A UTF-8 BOM is stripped. Records follow RFC 4180 quoting (`"..."` with `""` escapes); quoted
  fields may contain delimiters. Fields are line based: a quoted field may not span lines.
- Blank lines are skipped; reported line numbers are 1-based physical line numbers.
- The first record is treated as a header when it contains no numeric field and its first field
  is not an ISO-8601 timestamp; otherwise the file is headerless with the fixed positional order
  `time, open, high, low, close, volume`.
- Extra columns are ignored. A data row missing any required column is skipped.

### 3.2 JSON

- The root is either an array of rows or an object containing an array of rows.
  - In an object root, the rows array is the first array field whose key is a conventional rows
    key: `bars`, `data`, `candles`, `klines`, `result`, `values`, `ohlcv`, `rows`, `records`
    or `items` (case/separator-insensitive). Every other field is ignored regardless of its
    contents or position — including metadata arrays such as `"tags": ["a", "b"]` and arrays
    of objects under other keys such as `"warnings": [...]` — so the selection is independent
    of key order. An object root without a conventional rows array is rejected with
    `ImportError::InvalidStructure`; use a top-level array for non-conventional shapes.
- Rows are objects keyed by column name, or arrays in positional order. All rows must have the
  same shape (object or array).
- A leading array row made only of header-like strings (no numeric fields, first field not an
  ISO-8601 timestamp) is treated as a header row and does not count as a data row.
- Rows are parsed one at a time; a row that is not an object or array is an error.
- For object rows, `headers` in the report are the keys of the first row in the map's iteration
  order.

### 3.3 Column names

Without an explicit `ColumnMap`, headers/keys are matched against aliases after normalizing
(lowercase, trimming and removing spaces, `_`, `-`, `.`, `/`, `:`):

| Field | Aliases |
|---|---|
| time | `time`, `timestamp`, `ts`, `date`, `datetime`, `opentime`, `opentimestamp`, `starttime`, `starttimestamp`, `t`, `epoch`, `unix` |
| open | `open`, `o`, `openprice` |
| high | `high`, `h`, `highprice`, `max` |
| low | `low`, `l`, `lowprice`, `min` |
| close | `close`, `c`, `closeprice`, `last`, `lastprice`, `price` |
| volume | `volume`, `vol`, `v`, `basevolume`, `baseassetvolume`, `volumebase`, `qty`, `quantity` |

An explicit `ColumnMap` maps each canonical field to a source column name (matched with the same
normalization). Assigning one source column to two fields is rejected. Missing columns fail the
import with `ImportError::MissingColumns`.

### 3.4 Timestamps

- Numeric epochs: integer or decimal values. Auto-detection samples the leading data rows (up to
  `UNIT_SAMPLE_ROWS = 16`): the first parseable sample selects numeric epochs or ISO-8601; for
  numeric epochs the largest absolute magnitude selects the unit — `>= 1e14` is microseconds,
  `>= 1e11` is milliseconds, anything smaller is seconds. `ImportOptions::timestamp_unit`
  overrides detection explicitly. When the sampled rows contain no parseable timestamp, the
  unit stays unknown (`detected_unit = None`): no row is decoded with a guessed unit and every
  data row (including later rows that would parse) is skipped as `InvalidTimestamp`. Set an
  explicit `timestamp_unit` to import such files.
- Conversion: seconds multiply by 1000 (checked), microseconds divide by 1000 (truncating),
  decimal values round to the nearest millisecond. Out-of-range values are skipped as
  `InvalidTimestamp`.
- ISO-8601 (auto-detected when the first parseable sample is not numeric):
  `YYYY-MM-DD`, optionally followed by `T`, `t` or a space and `HH:MM`, `HH:MM:SS` or
  `HH:MM:SS.fff...`, optionally followed by `Z`, `z` or `±HH:MM` / `±HHMM` / `±HH`.
  Values without an offset are treated as UTC; fractional digits beyond milliseconds truncate.

### 3.5 Row validation and report accounting

- `rows_read`: data rows read (header rows excluded, skipped rows included).
- `rows_accepted`: valid rows accepted before duplicate collapsing. For
  `DuplicatePolicy::Reject`, duplicate rows are skipped and not counted here.
- `rows_skipped`: details (line number + reason) for up to `MAX_RECORDED_SKIPS = 1000` skipped
  rows; `rows_skipped_total` is the exact count and always equals `rows_read - rows_accepted`.
- `duplicates_removed`: rows discarded because their timestamp duplicated an earlier row. For
  `KeepLatest` and `KeepFirst` these are accepted rows collapsed out of the final bars
  (`bars.len() == rows_accepted - duplicates_removed`); for `Reject` these are the duplicate
  rows that were rejected and skipped (they also count in `rows_skipped_total`, and
  `bars.len() == rows_accepted`).
- `detected_unit`: the unit/format used (the explicit override when set); `None` when
  auto-detection found no parseable timestamp among the sampled rows (see 3.4; no row is then
  decoded).
- `headers` / `header_detected`: source column names and whether column names came from the
  input rather than the canonical positional defaults: a CSV header row, a JSON header-name
  array row, or the object keys of the first JSON object row. Headerless inputs report the
  canonical positional names with `header_detected = false`.

Skip reasons: `MissingField`, `InvalidTimestamp`, `InvalidNumber`, `InvalidBar(BarError)`
(non-finite value, negative volume or inconsistent high/low range) and `DuplicateTimestamp`.
Output bars are sorted ascending by open time with unique timestamps.

### 3.6 Limits and cancellation

`DEFAULT_MAX_IMPORT_ROWS = 1_000_000` (`ImportOptions::max_rows`; exceeding it returns
`ImportError::TooManyRows`), `MAX_IMPORT_BYTES = 512 MiB`, `MAX_LINE_BYTES = 1 MiB`.
Cancellation is polled before every row and again at finish through `CancelFlag` (implemented by
`CancelToken` and by any `Fn() -> bool`); a cancelled import returns
`ImportError::Cancelled` and no partial result.

## 4. Aggregation, series cache, gaps and merge

- **Aggregation** groups bars into epoch-aligned UTC buckets of the target timeframe (weeks start
  on epoch-aligned Thursdays, consistent with `Timeframe::bucket_start`). Only complete buckets
  (exactly one closed source bar per source slot) become closed target bars; incomplete buckets
  are omitted. A forming bar that is aligned to the source timeframe grid and newer than the
  last closed bar is aggregated with the closed bars that precede it in its target bucket and
  returned as the target forming bar; a forming bar whose open time is not aligned to the
  source grid is ignored, so a forming bar can never duplicate a closed target bucket.
- **SeriesStore** keeps closed history strictly ascending and unique, never mixes forming bars
  into closed history, finalizes a forming bar exactly once when a closed bar with the same
  timestamp arrives, treats identical updates as idempotent (no revision bump), rejects
  conflicting or out-of-order closed bars and evicts the oldest closed bars beyond the per-series
  cap. `insert_history` with an empty history for an unknown series is a no-op (no entry is
  created and the revision does not advance).
- **Gap detection** reports each run of missing bar slots between consecutive closed bars of a
  normalized series. **History merge** adds fetched bars that are missing from existing history
  (including older bars that fill gaps), keeps identical overlaps once, and reports conflicting
  overlaps according to `MergePolicy` (`KeepExisting`, `PreferFetched`, atomic
  `RejectConflicts`).

## 5. Full interval catalogue, session alignment and range bars (P3)

`ochart-core::Timeframe` covers the complete TradingView-style interval catalogue:

| Group | Canonical codes | Helper |
| --- | --- | --- |
| SECONDS | `1s, 5s, 10s, 15s, 30s, 45s` | `Timeframe::SECONDS_PRESETS` |
| MINUTES | `1m, 2m, 3m, 5m, 10m, 15m, 30m, 45m` | `Timeframe::MINUTES_PRESETS` |
| HOURS | `1h, 2h, 3h, 4h` | `Timeframe::HOURS_PRESETS` |
| DAYS | `1D, 1W, 1M, 3M, 6M, 12M` | `Timeframe::DAY_PRESETS` |
| TICKS | `1T, 10T, 100T, 1000T` | `Timeframe::TICK_PRESETS` |
| RANGES | `1R, 10R, 100R, 1000R` | `Timeframe::RANGE_PRESETS` |

- `Timeframe::GROUPS` and `Timeframe::ALL_PRESETS` provide the grouped and flat dropdown
  catalogue; `Timeframe::DEFAULT_FAVORITES` is `1m, 5m, 15m, 1h, 4h, 1D, 1W, 1M`.
- `Timeframe::code()` remains the canonical storage/cache key (legacy `1d`/`1w` stay lowercase);
  `Timeframe::display_code()` returns the uppercase UI labels (`1D`, `1W`, `1M`, `3M`, `6M`, `12M`).
- `FromStr` accepts arbitrary validated `<N>s` (1..=86400), `<N>m` (1..=10000), `<N>h`
  (1..=2400), `<N>D` (1..=36500), `<N>W` (1..=5214), `<N>M` (1..=120), `<N>T` and `<N>R`
  (1..=1,000,000), plus `1D`/`1W` label aliases. All values are checked; no leading zeros, signs, decimals or
  whitespace are accepted. `is_seconds()`, `is_range()`, `is_tick()`, `is_calendar()`,
  `range_count()`, `tick_count()` and `duration_ms()` expose the kind and nominal duration.
- **Bucket boundaries:** `bucket_start`/`bucket_bounds` align fixed-duration timeframes to the
  Unix epoch (preserving legacy Thursday-aligned `W1`), and align calendar-month intervals to
  January-based month multiples with exact Gregorian month lengths. Session-aligned hooks
  `bucket_start_with_session`/`bucket_bounds_with_session` and
  `aggregate_closed_with_session`/`aggregate_with_forming_and_session` accept a
  `SessionCalendar` (bundled IANA timezone, local session open minute, week-start weekday)
  for exchanges whose daily, weekly or monthly boundaries do not sit at UTC midnight.
- **Aggregation:** `ochart-data` still emits only complete buckets (one contiguous closed source
  bar per source slot, verified via source bucket bounds) and one provisional forming bucket
  newer than the last closed source bar. Calendar months aggregate from daily bars using exact
  month boundaries (31-day January, 28-day February, ...), never 30-day approximations.
- **Range bars (`crates/ochart-data/src/range.rs`):** `RangeBarBuilder`, `build_range_history`
  and `build_aligned_range_bars` build `nR` bars from validated raw `Trade` values in minimum-tick
  units (`threshold = n * min_tick`, with a `1e-9` relative tolerance for decimal prices). A bar
  opens at the first trade's price (`reference = open`), closes on the first subsequent trade at
  or beyond `reference ± threshold`, sets close to the triggering trade price, high/low to trade
  price extrema, volume to summed base quantity and open time to the first trade time (nudged by
  +1 ms only on a same-millisecond clash with the previous closed bar time, so timestamps stay
  strictly ascending). Trades are sorted deterministically and deduplicated by venue id or
  canonical `(time, price, quantity, side)` fingerprint over a bounded 8,192-entry window;
  trades older than the open forming bar are dropped as late. Range bars are never synthesized
  from candles, and no history is invented or interpolated.
