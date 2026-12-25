//! Streaming CSV reader for OHLCV import.
//!
//! The reader is line based and bounded: each physical line is capped at [`MAX_LINE_BYTES`] and
//! the whole input at [`MAX_IMPORT_BYTES`]. Records are parsed according to RFC 4180 quoting
//! rules with a delimiter auto-detected from the first record (comma, semicolon or tab). Blank
//! lines are skipped while physical line numbers keep counting so reports point at the real line.

use std::io::BufRead;

use super::fields::{
    ColumnField, ColumnIndices, ColumnResolutionError, is_header_record, resolve_columns,
};
use super::{
    ImportError, ImportOptions, ImportResult, ImportSink, MAX_IMPORT_BYTES, MAX_LINE_BYTES,
    RawNumber, RawRow, RawTime, SkipReason,
};
use crate::cancel::CancelFlag;

pub(crate) fn import_buffered<R: BufRead>(
    reader: R,
    options: &ImportOptions,
    cancel: &dyn CancelFlag,
) -> Result<ImportResult, ImportError> {
    import_buffered_from(reader, options, cancel, 0, 0)
}

/// Like [`import_buffered`], continuing after leading whitespace that format sniffing already
/// consumed: `skipped_bytes` keeps the byte budget cumulative and `skipped_newlines` keeps
/// reported line numbers physical.
pub(crate) fn import_buffered_from<R: BufRead>(
    reader: R,
    options: &ImportOptions,
    cancel: &dyn CancelFlag,
    skipped_bytes: u64,
    skipped_newlines: u64,
) -> Result<ImportResult, ImportError> {
    let mut lines = LineReader::new(reader, skipped_bytes, skipped_newlines);
    let Some((first_line, first_text)) = lines.next_line()? else {
        return Err(ImportError::EmptyInput);
    };
    let delimiter = detect_delimiter(&first_text);
    let mut fields: Vec<String> = Vec::new();
    parse_csv_record_into(&first_text, delimiter, &mut fields).map_err(|message| {
        ImportError::Csv {
            line: first_line,
            message,
        }
    })?;
    let mut sink = ImportSink::new(options, cancel);
    let (indices, first_is_data) = if is_header_record(&fields) {
        let indices = resolve_columns(&fields, options.column_map.as_ref())
            .map_err(ColumnResolutionError::into_import_error)?;
        sink.set_headers(std::mem::take(&mut fields), true);
        (indices, false)
    } else {
        sink.set_headers(default_headers(), false);
        (ColumnIndices::positional(), true)
    };
    if first_is_data {
        feed_row(&mut sink, first_line, &fields, &indices)?;
    }
    while let Some((line, text)) = lines.next_line()? {
        parse_csv_record_into(&text, delimiter, &mut fields)
            .map_err(|message| ImportError::Csv { line, message })?;
        feed_row(&mut sink, line, &fields, &indices)?;
    }
    sink.finish()
}

fn default_headers() -> Vec<String> {
    ColumnField::ALL
        .iter()
        .map(|field| field.canonical_name().to_owned())
        .collect()
}

fn feed_row(
    sink: &mut ImportSink<'_>,
    line: u64,
    fields: &[String],
    indices: &ColumnIndices,
) -> Result<(), ImportError> {
    sink.begin_row()?;
    let value =
        |field: ColumnField| -> Option<&str> { fields.get(indices.get(field)).map(String::as_str) };
    let time = value(ColumnField::Time);
    let open = value(ColumnField::Open);
    let high = value(ColumnField::High);
    let low = value(ColumnField::Low);
    let close = value(ColumnField::Close);
    let volume = value(ColumnField::Volume);
    match (time, open, high, low, close, volume) {
        (Some(time), Some(open), Some(high), Some(low), Some(close), Some(volume)) => sink
            .push_raw(RawRow {
                line,
                time: RawTime::Text(time),
                open: RawNumber::Text(open),
                high: RawNumber::Text(high),
                low: RawNumber::Text(low),
                close: RawNumber::Text(close),
                volume: RawNumber::Text(volume),
            }),
        (time, open, high, low, close, volume) => {
            let candidates = [
                (ColumnField::Time, time),
                (ColumnField::Open, open),
                (ColumnField::High, high),
                (ColumnField::Low, low),
                (ColumnField::Close, close),
                (ColumnField::Volume, volume),
            ];
            let missing = candidates
                .into_iter()
                .find_map(|(field, value)| value.is_none().then_some(field))
                .unwrap_or(ColumnField::Time);
            sink.push_skip(
                line,
                SkipReason::MissingField {
                    column: missing.canonical_name(),
                },
            )
        }
    }
}

struct LineReader<R: BufRead> {
    reader: R,
    bytes_read: u64,
    line: u64,
}

impl<R: BufRead> LineReader<R> {
    fn new(reader: R, bytes_read: u64, line: u64) -> Self {
        Self {
            reader,
            bytes_read,
            line,
        }
    }

    /// Reads the next non-blank physical line, returning its 1-based line number and text
    /// without the line terminator.
    fn next_line(&mut self) -> Result<Option<(u64, String)>, ImportError> {
        loop {
            let mut buffer: Vec<u8> = Vec::new();
            loop {
                let available = self.reader.fill_buf()?;
                if available.is_empty() {
                    break;
                }
                let newline = available.iter().position(|&byte| byte == b'\n');
                let chunk_len = newline.map_or(available.len(), |position| position + 1);
                let next_total = self.bytes_read.saturating_add(chunk_len as u64);
                if next_total > MAX_IMPORT_BYTES {
                    return Err(ImportError::LimitExceeded("import size"));
                }
                if buffer.len().saturating_add(chunk_len) > MAX_LINE_BYTES {
                    return Err(ImportError::LimitExceeded("CSV line length"));
                }
                buffer.extend_from_slice(available.get(..chunk_len).unwrap_or(&[]));
                self.reader.consume(chunk_len);
                self.bytes_read = next_total;
                if newline.is_some() {
                    break;
                }
            }
            if buffer.is_empty() {
                return Ok(None);
            }
            self.line += 1;
            while matches!(buffer.last(), Some(b'\n') | Some(b'\r')) {
                buffer.pop();
            }
            let text = String::from_utf8(buffer).map_err(|_| ImportError::Csv {
                line: self.line,
                message: "line is not valid UTF-8".to_owned(),
            })?;
            if text.trim().is_empty() {
                continue;
            }
            return Ok(Some((self.line, text)));
        }
    }
}

/// Picks the delimiter among comma, semicolon and tab that occurs most often outside quotes in
/// the first record. Defaults to comma when none occurs.
fn detect_delimiter(line: &str) -> char {
    let mut best = (',', 0usize);
    for candidate in [',', ';', '\t'] {
        let mut count = 0usize;
        let mut in_quotes = false;
        for character in line.chars() {
            if character == '"' {
                in_quotes = !in_quotes;
            } else if character == candidate && !in_quotes {
                count += 1;
            }
        }
        if count > best.1 {
            best = (candidate, count);
        }
    }
    best.0
}

/// Parses one CSV record into `fields`, reusing the strings already in the vector (by index)
/// so repeated calls allocate nothing for plain unquoted rows.
fn parse_csv_record_into(
    line: &str,
    delimiter: char,
    fields: &mut Vec<String>,
) -> Result<(), String> {
    let mut field_count = 1usize;
    reset_field(fields, 0);
    let mut characters = line.chars().peekable();
    let mut in_quotes = false;
    let mut quoted_field = false;
    let mut field_started = false;
    let mut after_quote = false;
    while let Some(character) = characters.next() {
        let current_index = field_count - 1;
        if in_quotes {
            let Some(current) = fields.get_mut(current_index) else {
                return Err("CSV record buffer is unavailable".to_owned());
            };
            if character == '"' {
                if characters.peek() == Some(&'"') {
                    characters.next();
                    current.push('"');
                } else {
                    in_quotes = false;
                    after_quote = true;
                }
            } else {
                current.push(character);
            }
            continue;
        }
        if character == delimiter {
            trim_field(fields, current_index, quoted_field);
            field_count += 1;
            reset_field(fields, current_index + 1);
            quoted_field = false;
            field_started = false;
            after_quote = false;
            continue;
        }
        if after_quote {
            if character.is_whitespace() {
                continue;
            }
            return Err(format!(
                "unexpected character '{character}' after closing quote"
            ));
        }
        let Some(current) = fields.get_mut(current_index) else {
            return Err("CSV record buffer is unavailable".to_owned());
        };
        if character == '"' && !field_started && current.trim().is_empty() {
            current.clear();
            in_quotes = true;
            quoted_field = true;
            field_started = true;
            continue;
        }
        if !character.is_whitespace() {
            field_started = true;
        }
        current.push(character);
    }
    if in_quotes {
        return Err("unterminated quoted field".to_owned());
    }
    trim_field(fields, field_count - 1, quoted_field);
    fields.truncate(field_count);
    Ok(())
}

/// Clears the string at `index`, pushing a fresh one when the buffer is shorter.
fn reset_field(fields: &mut Vec<String>, index: usize) {
    match fields.get_mut(index) {
        Some(field) => field.clear(),
        None => fields.push(String::new()),
    }
}

/// Trims the unquoted field at `index` in place; quoted fields keep their content verbatim.
fn trim_field(fields: &mut [String], index: usize, quoted: bool) {
    if quoted {
        return;
    }
    let Some(current) = fields.get_mut(index) else {
        return;
    };
    let trimmed = current.trim();
    if trimmed.len() != current.len() {
        let owned = trimmed.to_owned();
        *current = owned;
    }
}

#[cfg(test)]
fn parse_csv_record(line: &str, delimiter: char) -> Result<Vec<String>, String> {
    let mut fields = Vec::new();
    parse_csv_record_into(line, delimiter, &mut fields)?;
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delimiter_detection_prefers_the_most_frequent_separator() {
        assert_eq!(detect_delimiter("time,open,high,low,close,volume"), ',');
        assert_eq!(detect_delimiter("time;open;high;low;close;volume"), ';');
        assert_eq!(
            detect_delimiter("time\topen\thigh\tlow\tclose\tvolume"),
            '\t'
        );
        assert_eq!(detect_delimiter("\"a,b,c\";d;e"), ';');
        assert_eq!(detect_delimiter("single"), ',');
    }

    #[test]
    fn records_parse_quotes_escapes_and_trailing_fields() {
        assert_eq!(
            parse_csv_record("a, b ,c", ',').expect("parse"),
            vec!["a", "b", "c"]
        );
        assert_eq!(
            parse_csv_record("\"a,b\",\"say \"\"hi\"\"\",c", ',').expect("parse"),
            vec!["a,b", "say \"hi\"", "c"]
        );
        assert_eq!(
            parse_csv_record("a,b,", ',').expect("parse"),
            vec!["a", "b", ""]
        );
        assert_eq!(
            parse_csv_record(" \"quoted\" , x", ',').expect("parse"),
            vec!["quoted", "x"]
        );
        assert_eq!(
            parse_csv_record("\"2024-01-01 00:00:00\",10", ',').expect("parse"),
            vec!["2024-01-01 00:00:00", "10"]
        );
        assert_eq!(parse_csv_record("\"\"", ',').expect("parse"), vec![""]);
    }

    #[test]
    fn malformed_records_are_rejected() {
        assert!(parse_csv_record("\"unterminated,10", ',').is_err());
        assert!(parse_csv_record("\"closed\"x,10", ',').is_err());
    }

    #[test]
    fn parse_into_reuses_buffers_and_truncates_stale_fields() {
        let mut fields = Vec::new();
        parse_csv_record_into("a,b,c", ',', &mut fields).expect("parse");
        let capacity_before = fields[0].capacity();
        assert!(capacity_before >= 1);
        let pointers: Vec<*const u8> = fields.iter().map(|field| field.as_ptr()).collect();
        parse_csv_record_into("x,y", ',', &mut fields).expect("parse");
        assert_eq!(fields, vec!["x", "y"]);
        let pointers_after: Vec<*const u8> = fields.iter().map(|field| field.as_ptr()).collect();
        assert_eq!(pointers[..2], pointers_after[..2]);
        // Growing past the previous field count still works and truncates afterwards.
        parse_csv_record_into("1,2,3,4", ',', &mut fields).expect("parse");
        assert_eq!(fields, vec!["1", "2", "3", "4"]);
        parse_csv_record_into("only", ',', &mut fields).expect("parse");
        assert_eq!(fields, vec!["only"]);
    }

    #[test]
    fn quoted_fields_can_contain_delimiters() {
        let record = parse_csv_record("\"1,234.5\",10,11,9,10.5,100", ',').expect("parse");
        assert_eq!(record[0], "1,234.5");
        assert_eq!(record.len(), 6);
    }
}
