//! Streaming JSON reader for OHLCV import.
//!
//! Rows are deserialized one at a time through `serde` visitors, so memory stays bounded by the
//! largest single row rather than the file size. The accepted shapes are:
//!
//! - a top-level array of rows, or a top-level object containing an array field with a
//!   conventional rows key (`bars`, `data`, `candles`, `klines`, `result`, `values`, `ohlcv`,
//!   `rows`, `records` or `items`, matched case- and separator-insensitively). The first such
//!   array field in object order is streamed as rows; every other field - including arrays under
//!   other keys such as `"tags": ["a", "b"]` or `"warnings": [...]` - is ignored regardless
//!   of its contents or position, so the selection is independent of key order;
//! - object rows keyed by column name, or array rows in positional order with an optional leading
//!   array of header names.

use std::io::{self, BufRead, Read};

use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use super::fields::{
    ColumnField, ColumnIndices, ColumnResolutionError, is_header_record, normalize_name,
    resolve_columns,
};
use super::{
    ImportError, ImportOptions, ImportResult, ImportSink, MAX_IMPORT_BYTES, RawNumber, RawRow,
    RawTime, SkipReason,
};
use crate::cancel::CancelFlag;

pub(crate) fn import_buffered<R: BufRead>(
    mut reader: R,
    options: &ImportOptions,
    cancel: &dyn CancelFlag,
) -> Result<ImportResult, ImportError> {
    let skipped_bytes = skip_leading_whitespace(&mut reader)?;
    import_after_whitespace(reader, options, cancel, skipped_bytes)
}

/// Continues a JSON import after `skipped_bytes` of leading whitespace were already consumed by
/// format sniffing; the skipped bytes still count toward [MAX_IMPORT_BYTES].
pub(crate) fn import_after_whitespace<R: BufRead>(
    reader: R,
    options: &ImportOptions,
    cancel: &dyn CancelFlag,
    skipped_bytes: u64,
) -> Result<ImportResult, ImportError> {
    let Some(remaining) = MAX_IMPORT_BYTES.checked_sub(skipped_bytes) else {
        return Err(ImportError::LimitExceeded("import size"));
    };
    let mut limited = LimitedRead::new(reader, remaining);
    let mut stream = JsonStream::new(options, cancel);
    let outcome = {
        let mut deserializer = serde_json::Deserializer::from_reader(&mut limited);
        let seed = RootSeed {
            stream: &mut stream,
        };
        match seed.deserialize(&mut deserializer) {
            Ok(()) => deserializer.end(),
            Err(error) => Err(error),
        }
    };
    if let Some(error) = stream.stop.take() {
        return Err(error);
    }
    if limited.exceeded() {
        return Err(ImportError::LimitExceeded("import size"));
    }
    if let Some(error) = limited.take_error() {
        return Err(ImportError::Io(error));
    }
    if let Err(error) = outcome {
        if error.is_io() {
            let kind = error.io_error_kind().unwrap_or(io::ErrorKind::Other);
            return Err(ImportError::Io(io::Error::new(kind, error.to_string())));
        }
        return Err(ImportError::Json(error.to_string()));
    }
    stream.finish()
}

/// Skips leading whitespace and returns how many bytes were consumed.
///
/// Returns [`ImportError::EmptyInput`] for blank input and [`ImportError::LimitExceeded`] when
/// the whitespace alone exceeds [`MAX_IMPORT_BYTES`].
fn skip_leading_whitespace<R: BufRead>(reader: &mut R) -> Result<u64, ImportError> {
    let mut skipped = 0u64;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Err(ImportError::EmptyInput);
        }
        let whitespace = available
            .iter()
            .position(|byte| !byte.is_ascii_whitespace())
            .unwrap_or(available.len());
        skipped = skipped.saturating_add(whitespace as u64);
        if skipped > MAX_IMPORT_BYTES {
            return Err(ImportError::LimitExceeded("import size"));
        }
        let done = whitespace < available.len();
        reader.consume(whitespace);
        if done {
            return Ok(skipped);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RootKind {
    Array,
    Object,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowShape {
    Object,
    Array,
}

struct JsonStream<'a> {
    sink: ImportSink<'a>,
    options: &'a ImportOptions,
    row_ordinal: u64,
    root_kind: Option<RootKind>,
    found_rows_container: bool,
    row_shape: Option<RowShape>,
    headers_set: bool,
    saw_data_row: bool,
    array_header_checked: bool,
    array_indices: Option<ColumnIndices>,
    cached_keys: Vec<String>,
    cached_indices: Option<ColumnIndices>,
    stop: Option<ImportError>,
}

impl<'a> JsonStream<'a> {
    fn new(options: &'a ImportOptions, cancel: &'a dyn CancelFlag) -> Self {
        Self {
            sink: ImportSink::new(options, cancel),
            options,
            row_ordinal: 0,
            root_kind: None,
            found_rows_container: false,
            row_shape: None,
            headers_set: false,
            saw_data_row: false,
            array_header_checked: false,
            array_indices: None,
            cached_keys: Vec::new(),
            cached_indices: None,
            stop: None,
        }
    }

    fn fail<T, E: de::Error>(&mut self, error: ImportError) -> Result<T, E> {
        let message = error.to_string();
        self.stop = Some(error);
        Err(E::custom(message))
    }

    fn invalid_root<E: de::Error>(&mut self) -> Result<(), E> {
        self.fail(ImportError::InvalidStructure(
            ROWS_CONTAINER_EXPECTATION.to_owned(),
        ))
    }

    fn skip_row<E: de::Error>(&mut self, line: u64, reason: SkipReason) -> Result<(), E> {
        match self.sink.push_skip(line, reason) {
            Ok(()) => Ok(()),
            Err(error) => self.fail(error),
        }
    }

    fn drain_rows<'de, A: SeqAccess<'de>>(&mut self, seq: &mut A) -> Result<(), A::Error> {
        while let Some(value) = seq.next_element::<Value>()? {
            self.row_ordinal = self.row_ordinal.saturating_add(1);
            self.handle_row::<A::Error>(value)?;
        }
        Ok(())
    }

    fn handle_row<E: de::Error>(&mut self, value: Value) -> Result<(), E> {
        match value {
            Value::Object(map) => self.handle_object_row::<E>(map),
            Value::Array(items) => self.handle_array_row::<E>(items),
            _ => self.fail(ImportError::InvalidStructure(format!(
                "JSON row {} is not an object or an array",
                self.row_ordinal
            ))),
        }
    }

    fn handle_object_row<E: de::Error>(&mut self, map: Map<String, Value>) -> Result<(), E> {
        if matches!(self.row_shape, Some(RowShape::Array)) {
            return self.fail(ImportError::InvalidStructure(
                "JSON input mixes object and array rows".to_owned(),
            ));
        }
        self.row_shape = Some(RowShape::Object);
        // serde_json maps preserve a stable key order, so rows that share the same key set reuse
        // the previous column mapping without re-normalizing every key.
        let keys_unchanged = self.cached_indices.is_some()
            && self.cached_keys.len() == map.len()
            && map
                .keys()
                .zip(self.cached_keys.iter())
                .all(|(key, cached)| key == cached);
        let indices = if keys_unchanged {
            let Some(indices) = self.cached_indices else {
                return self.fail(ImportError::InvalidStructure(
                    "JSON object column mapping was lost".to_owned(),
                ));
            };
            indices
        } else {
            let keys: Vec<String> = map.keys().cloned().collect();
            if !self.headers_set {
                self.headers_set = true;
                self.sink.set_headers(keys.clone(), true);
            }
            match resolve_columns(&keys, self.options.column_map.as_ref()) {
                Ok(indices) => {
                    self.cached_keys = keys;
                    self.cached_indices = Some(indices);
                    indices
                }
                Err(ColumnResolutionError::Duplicate(name)) => {
                    return self.fail(ColumnResolutionError::Duplicate(name).into_import_error());
                }
                Err(error @ ColumnResolutionError::Missing(_)) => {
                    if !self.saw_data_row {
                        return self.fail(error.into_import_error());
                    }
                    self.saw_data_row = true;
                    if let Err(error) = self.sink.begin_row() {
                        return self.fail(error);
                    }
                    let field = error.first_missing_field().unwrap_or(ColumnField::Time);
                    let line = self.row_ordinal;
                    return self.skip_row(
                        line,
                        SkipReason::MissingField {
                            column: field.canonical_name(),
                        },
                    );
                }
            }
        };
        self.saw_data_row = true;
        if let Err(error) = self.sink.begin_row() {
            return self.fail(error);
        }
        let line = self.row_ordinal;
        let mut values: [Option<&Value>; 6] = [const { None }; 6];
        for field in ColumnField::ALL {
            let Some(key) = self.cached_keys.get(indices.get(field)) else {
                return self.skip_row(
                    line,
                    SkipReason::MissingField {
                        column: field.canonical_name(),
                    },
                );
            };
            let Some(value) = map.get(key.as_str()) else {
                return self.skip_row(
                    line,
                    SkipReason::MissingField {
                        column: field.canonical_name(),
                    },
                );
            };
            values[field.slot()] = Some(value);
        }
        let [
            Some(time_value),
            Some(open_value),
            Some(high_value),
            Some(low_value),
            Some(close_value),
            Some(volume_value),
        ] = values
        else {
            return self.skip_row(line, SkipReason::MissingField { column: "time" });
        };
        let Some(time) = raw_time_from_value(time_value) else {
            return self.skip_row(line, SkipReason::InvalidTimestamp);
        };
        let Some(open) = raw_number_from_value(open_value) else {
            return self.skip_row(line, SkipReason::InvalidNumber { column: "open" });
        };
        let Some(high) = raw_number_from_value(high_value) else {
            return self.skip_row(line, SkipReason::InvalidNumber { column: "high" });
        };
        let Some(low) = raw_number_from_value(low_value) else {
            return self.skip_row(line, SkipReason::InvalidNumber { column: "low" });
        };
        let Some(close) = raw_number_from_value(close_value) else {
            return self.skip_row(line, SkipReason::InvalidNumber { column: "close" });
        };
        let Some(volume) = raw_number_from_value(volume_value) else {
            return self.skip_row(line, SkipReason::InvalidNumber { column: "volume" });
        };
        match self.sink.push_raw(RawRow {
            line,
            time,
            open,
            high,
            low,
            close,
            volume,
        }) {
            Ok(()) => Ok(()),
            Err(error) => self.fail(error),
        }
    }

    fn handle_array_row<E: de::Error>(&mut self, items: Vec<Value>) -> Result<(), E> {
        if matches!(self.row_shape, Some(RowShape::Object)) {
            return self.fail(ImportError::InvalidStructure(
                "JSON input mixes object and array rows".to_owned(),
            ));
        }
        self.row_shape = Some(RowShape::Array);
        if !self.array_header_checked {
            self.array_header_checked = true;
            if let Some(header_fields) = string_header(&items)
                && is_header_record(&header_fields)
            {
                let indices =
                    match resolve_columns(&header_fields, self.options.column_map.as_ref()) {
                        Ok(indices) => indices,
                        Err(error) => return self.fail(error.into_import_error()),
                    };
                self.array_indices = Some(indices);
                self.sink.set_headers(header_fields, true);
                return Ok(());
            }
        }
        if self.array_indices.is_none() {
            self.array_indices = Some(ColumnIndices::positional());
            self.sink.set_headers(
                ColumnField::ALL
                    .iter()
                    .map(|field| field.canonical_name().to_owned())
                    .collect(),
                false,
            );
        }
        let Some(indices) = self.array_indices else {
            return self.fail(ImportError::InvalidStructure(
                "JSON array rows could not be mapped to columns".to_owned(),
            ));
        };
        self.saw_data_row = true;
        if let Err(error) = self.sink.begin_row() {
            return self.fail(error);
        }
        let line = self.row_ordinal;
        let mut values: [Option<&Value>; 6] = [const { None }; 6];
        for field in ColumnField::ALL {
            let Some(value) = items.get(indices.get(field)) else {
                return self.skip_row(
                    line,
                    SkipReason::MissingField {
                        column: field.canonical_name(),
                    },
                );
            };
            values[field.slot()] = Some(value);
        }
        let [
            Some(time_value),
            Some(open_value),
            Some(high_value),
            Some(low_value),
            Some(close_value),
            Some(volume_value),
        ] = values
        else {
            return self.skip_row(line, SkipReason::MissingField { column: "time" });
        };
        let Some(time) = raw_time_from_value(time_value) else {
            return self.skip_row(line, SkipReason::InvalidTimestamp);
        };
        let Some(open) = raw_number_from_value(open_value) else {
            return self.skip_row(line, SkipReason::InvalidNumber { column: "open" });
        };
        let Some(high) = raw_number_from_value(high_value) else {
            return self.skip_row(line, SkipReason::InvalidNumber { column: "high" });
        };
        let Some(low) = raw_number_from_value(low_value) else {
            return self.skip_row(line, SkipReason::InvalidNumber { column: "low" });
        };
        let Some(close) = raw_number_from_value(close_value) else {
            return self.skip_row(line, SkipReason::InvalidNumber { column: "close" });
        };
        let Some(volume) = raw_number_from_value(volume_value) else {
            return self.skip_row(line, SkipReason::InvalidNumber { column: "volume" });
        };
        match self.sink.push_raw(RawRow {
            line,
            time,
            open,
            high,
            low,
            close,
            volume,
        }) {
            Ok(()) => Ok(()),
            Err(error) => self.fail(error),
        }
    }

    fn finish(self) -> Result<ImportResult, ImportError> {
        if !self.found_rows_container {
            return Err(ImportError::InvalidStructure(
                ROWS_CONTAINER_EXPECTATION.to_owned(),
            ));
        }
        self.sink.finish()
    }
}

fn raw_time_from_value(value: &Value) -> Option<RawTime<'_>> {
    match value {
        Value::String(text) => Some(RawTime::Text(text.as_str())),
        Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                Some(RawTime::Integer(integer))
            } else if let Some(unsigned) = number.as_u64() {
                Some(RawTime::Unsigned(unsigned))
            } else {
                number.as_f64().map(RawTime::Float)
            }
        }
        _ => None,
    }
}

fn raw_number_from_value(value: &Value) -> Option<RawNumber<'_>> {
    match value {
        Value::String(text) => Some(RawNumber::Text(text.as_str())),
        Value::Number(number) => number.as_f64().map(RawNumber::Float),
        _ => None,
    }
}

fn string_header(items: &[Value]) -> Option<Vec<String>> {
    let mut header = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Value::String(text) => header.push(text.clone()),
            _ => return None,
        }
    }
    Some(header)
}

struct RootSeed<'a, 's> {
    stream: &'s mut JsonStream<'a>,
}

impl<'de, 'a, 's> DeserializeSeed<'de> for RootSeed<'a, 's> {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<(), D::Error>
    where
        D: de::Deserializer<'de>,
    {
        deserializer.deserialize_any(RootVisitor {
            stream: self.stream,
        })
    }
}

struct RootVisitor<'a, 's> {
    stream: &'s mut JsonStream<'a>,
}

impl<'de, 'a, 's> Visitor<'de> for RootVisitor<'a, 's> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON array of OHLCV rows or an object containing one")
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<(), A::Error>
    where
        A: SeqAccess<'de>,
    {
        self.stream.root_kind = Some(RootKind::Array);
        self.stream.found_rows_container = true;
        self.stream.drain_rows(&mut seq)
    }

    fn visit_map<A>(self, mut map: A) -> Result<(), A::Error>
    where
        A: MapAccess<'de>,
    {
        self.stream.root_kind = Some(RootKind::Object);
        while let Some(key) = map.next_key::<String>()? {
            let preferred = is_rows_key(&key);
            map.next_value_seed(FieldSeed {
                stream: &mut *self.stream,
                preferred,
            })?;
        }
        Ok(())
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<(), E> {
        self.stream.invalid_root()
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<(), E> {
        self.stream.invalid_root()
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<(), E> {
        self.stream.invalid_root()
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<(), E> {
        self.stream.invalid_root()
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<(), E> {
        self.stream.invalid_root()
    }

    fn visit_unit<E: de::Error>(self) -> Result<(), E> {
        self.stream.invalid_root()
    }

    fn visit_none<E: de::Error>(self) -> Result<(), E> {
        self.stream.invalid_root()
    }
}

/// Error text used when a JSON document has no array of rows or no conventional rows array.
const ROWS_CONTAINER_EXPECTATION: &str = "JSON input must be an array of rows or an object with a rows array under a conventional key (bars, data, candles, klines, result, values, ohlcv, rows, records or items)";

/// Returns whether a root-object key conventionally names the rows array.
fn is_rows_key(key: &str) -> bool {
    matches!(
        normalize_name(key).as_str(),
        "bars"
            | "data"
            | "candles"
            | "klines"
            | "result"
            | "values"
            | "ohlcv"
            | "rows"
            | "records"
            | "items"
    )
}

struct FieldSeed<'a, 's> {
    stream: &'s mut JsonStream<'a>,
    preferred: bool,
}

impl<'de, 'a, 's> DeserializeSeed<'de> for FieldSeed<'a, 's> {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<(), D::Error>
    where
        D: de::Deserializer<'de>,
    {
        deserializer.deserialize_any(FieldVisitor {
            stream: self.stream,
            preferred: self.preferred,
        })
    }
}

/// Accepts any JSON value for fields of a root object. Only an array field whose key is a
/// conventional rows key is streamed as rows (the first such field); every other value is
/// ignored.
struct FieldVisitor<'a, 's> {
    stream: &'s mut JsonStream<'a>,
    preferred: bool,
}

impl<'de, 'a, 's> Visitor<'de> for FieldVisitor<'a, 's> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("any JSON value")
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<(), A::Error>
    where
        A: SeqAccess<'de>,
    {
        if !self.preferred || self.stream.found_rows_container {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            return Ok(());
        }
        self.stream.found_rows_container = true;
        self.stream.drain_rows(&mut seq)
    }

    fn visit_map<A>(self, mut map: A) -> Result<(), A::Error>
    where
        A: MapAccess<'de>,
    {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(())
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<(), E> {
        Ok(())
    }

    fn visit_string<E: de::Error>(self, _: String) -> Result<(), E> {
        Ok(())
    }

    fn visit_unit<E: de::Error>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_none<E: de::Error>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_some<D>(self, deserializer: D) -> Result<(), D::Error>
    where
        D: de::Deserializer<'de>,
    {
        deserializer.deserialize_any(self)
    }

    fn visit_bytes<E: de::Error>(self, _: &[u8]) -> Result<(), E> {
        Ok(())
    }
}

/// Reader adapter that fails once more than `limit` bytes are read, while still reporting a
/// clean EOF for inputs of exactly `limit` bytes.
struct LimitedRead<R> {
    inner: R,
    remaining: u64,
    exceeded: bool,
    error: Option<io::Error>,
}

impl<R: Read> LimitedRead<R> {
    fn new(inner: R, limit: u64) -> Self {
        Self {
            inner,
            remaining: limit,
            exceeded: false,
            error: None,
        }
    }

    fn exceeded(&self) -> bool {
        self.exceeded
    }

    fn take_error(&mut self) -> Option<io::Error> {
        self.error.take()
    }

    fn record_error(&mut self, error: io::Error) -> io::Error {
        let kind = error.kind();
        self.error = Some(error);
        io::Error::new(kind, "import read error")
    }
}

impl<R: Read> Read for LimitedRead<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            let mut probe = [0u8; 1];
            return match self.inner.read(&mut probe) {
                Ok(0) => Ok(0),
                Ok(_) => {
                    self.exceeded = true;
                    Err(io::Error::other("import size limit exceeded"))
                }
                Err(error) => Err(self.record_error(error)),
            };
        }
        let capacity = usize::try_from(self.remaining.min(buffer.len() as u64))
            .unwrap_or(buffer.len())
            .min(buffer.len());
        let Some(target) = buffer.get_mut(..capacity) else {
            return Ok(0);
        };
        match self.inner.read(target) {
            Ok(0) => Ok(0),
            Ok(read) => {
                self.remaining -= read as u64;
                Ok(read)
            }
            Err(error) => Err(self.record_error(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limited_reader_allows_exact_limit_and_rejects_one_more_byte() {
        let data = vec![b'a'; 16];
        let mut reader = LimitedRead::new(io::Cursor::new(data.clone()), 16);
        let mut output = Vec::new();
        reader.read_to_end(&mut output).expect("exact limit fits");
        assert_eq!(output, data);
        assert!(!reader.exceeded());

        let mut reader = LimitedRead::new(io::Cursor::new(vec![b'a'; 17]), 16);
        let mut output = Vec::new();
        assert!(reader.read_to_end(&mut output).is_err());
        assert!(reader.exceeded());
    }

    #[test]
    fn limited_reader_preserves_io_errors() {
        struct FailingReader;
        impl Read for FailingReader {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
            }
        }
        let mut reader = LimitedRead::new(FailingReader, 16);
        let mut buffer = [0u8; 4];
        assert!(reader.read(&mut buffer).is_err());
        let error = reader.take_error().expect("original error kept");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(!reader.exceeded());
    }

    #[test]
    fn raw_cells_borrow_strings_and_keep_number_kinds() {
        let text = Value::String("x".to_owned());
        assert!(matches!(
            raw_time_from_value(&text),
            Some(RawTime::Text("x"))
        ));
        assert!(matches!(
            raw_number_from_value(&text),
            Some(RawNumber::Text("x"))
        ));

        let integer = serde_json::json!(1_700_000_000_000i64);
        assert!(matches!(
            raw_time_from_value(&integer),
            Some(RawTime::Integer(1_700_000_000_000))
        ));
        assert!(
            matches!(raw_number_from_value(&integer), Some(RawNumber::Float(value)) if value == 1_700_000_000_000.0)
        );

        let float = serde_json::json!(10.5);
        assert!(
            matches!(raw_time_from_value(&float), Some(RawTime::Float(value)) if value == 10.5)
        );
        assert!(
            matches!(raw_number_from_value(&float), Some(RawNumber::Float(value)) if value == 10.5)
        );

        let unsigned = serde_json::json!(u64::MAX);
        assert!(matches!(
            raw_time_from_value(&unsigned),
            Some(RawTime::Unsigned(u64::MAX))
        ));

        for unsupported in [Value::Null, serde_json::json!(true), serde_json::json!([1])] {
            assert!(raw_time_from_value(&unsupported).is_none());
            assert!(raw_number_from_value(&unsupported).is_none());
        }
    }
}
