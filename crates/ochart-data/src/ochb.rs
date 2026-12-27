//! Columnar `.ochb` bar file format: writer, reader and corruption detection.
//!
//! An `.ochb` file stores closed bars in append-friendly segments. Every segment carries its
//! rows in typed, contiguous columns (time `i64`, open/high/low/close/volume `f64`, flags
//! `u8`) protected by CRC-32 checksums on the file header, the segment header, the column
//! payload block and the segment footer. See `docs/data-format.md` for the byte-level layout.
//!
//! Readers treat files as untrusted input: sizes, row counts and timestamps are validated
//! against explicit limits and every decoded row is re-validated as a [`ClosedBar`] before it is
//! returned. Malformed files produce an [`OchbError`], never a panic.

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

use ochart_core::{BarError, ClosedBar, Time};

use crate::crc32::crc32;
use crate::normalize::normalize_closed_bars;

/// Size of the fixed file header in bytes.
const HEADER_LEN: usize = 64;
/// File format version written and accepted by this implementation.
pub const OCHB_FORMAT_VERSION: u16 = 1;
/// Size of one segment header in bytes.
const SEGMENT_HEADER_LEN: usize = 48;
/// Size of one segment footer in bytes.
const SEGMENT_FOOTER_LEN: usize = 16;
/// Number of typed columns stored per segment (time, open, high, low, close, volume, flags).
const COLUMN_COUNT: u16 = 7;
/// Bytes used by one row across all columns (6 x 8-byte values + 1 flag byte).
const ROW_BYTES: usize = 49;
/// Flag bit marking a closed bar row. No other flag bits are defined in format version 1.
const FLAG_CLOSED: u8 = 0x01;
/// Maximum number of rows a single segment may contain (larger appends are split).
pub const MAX_ROWS_PER_SEGMENT: usize = 65_536;
/// Maximum accepted `.ochb` file size in bytes (512 MiB).
pub const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// Maximum number of rows accepted in one `.ochb` file.
pub const MAX_TOTAL_ROWS: u64 = 10_000_000;
/// Maximum number of segments accepted in one `.ochb` file.
pub const MAX_SEGMENTS: u64 = 1_000_000;

const MAGIC: &[u8; 8] = b"OCHARTDB";
const SEGMENT_MAGIC: &[u8; 4] = b"SEG1";
const FOOTER_MAGIC: &[u8; 4] = b"END1";

/// Error produced while writing or reading an `.ochb` file.
#[derive(Debug)]
pub enum OchbError {
    /// Underlying file system error.
    Io(io::Error),
    /// The file does not start with the `.ochb` magic bytes.
    BadMagic,
    /// The file uses a format version this implementation does not understand.
    UnsupportedVersion {
        /// Version stored in the file header.
        found: u16,
    },
    /// The file header is malformed; the string names the failed field.
    BadHeader(&'static str),
    /// The file ended before the structure it declares was complete.
    Truncated,
    /// A segment header is malformed; the string names the failed field.
    BadSegmentHeader {
        /// Zero-based index of the offending segment.
        segment: u64,
        /// Name of the field that failed validation.
        reason: &'static str,
    },
    /// A segment footer is malformed; the string names the failed field.
    BadSegmentFooter {
        /// Zero-based index of the offending segment.
        segment: u64,
        /// Name of the field that failed validation.
        reason: &'static str,
    },
    /// A segment payload block failed its CRC-32 check.
    ChecksumMismatch {
        /// Zero-based index of the offending segment.
        segment: u64,
        /// Checksum stored in the segment header.
        expected: u32,
        /// Checksum computed from the payload bytes.
        actual: u32,
    },
    /// A decoded row violates the closed-bar invariants.
    InvalidRow {
        /// Zero-based index of the offending segment.
        segment: u64,
        /// Zero-based row index inside the segment.
        row: usize,
        /// The violated bar invariant.
        reason: BarError,
    },
    /// A decoded row carries flag bits that format version 1 does not define.
    InvalidFlags {
        /// Zero-based index of the offending segment.
        segment: u64,
        /// Zero-based row index inside the segment.
        row: usize,
        /// The raw flags byte stored in the file.
        flags: u8,
    },
    /// Timestamps in the file are not strictly ascending.
    RowsNotAscending {
        /// Zero-based index of the offending segment.
        segment: u64,
        /// Zero-based row index inside the segment.
        row: usize,
    },
    /// A segment append supplied a timestamp equal to the previous bar's timestamp.
    DuplicateTime {
        /// The duplicated timestamp.
        time: Time,
    },
    /// A segment append supplied a timestamp older than the previous bar's timestamp.
    OutOfOrder {
        /// Timestamp of the previous bar.
        previous: Time,
        /// Timestamp of the out-of-order bar.
        time: Time,
    },
    /// A configured size or count limit was exceeded; the string names the limit.
    LimitExceeded(&'static str),
}

impl fmt::Display for OchbError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::BadMagic => formatter.write_str("not an OChart bar file (bad magic)"),
            Self::UnsupportedVersion { found } => write!(
                formatter,
                "unsupported .ochb format version {found}; expected {OCHB_FORMAT_VERSION}"
            ),
            Self::BadHeader(reason) => write!(formatter, "invalid .ochb header: {reason}"),
            Self::Truncated => formatter.write_str("unexpected end of .ochb file"),
            Self::BadSegmentHeader { segment, reason } => {
                write!(formatter, "invalid segment {segment} header: {reason}")
            }
            Self::BadSegmentFooter { segment, reason } => {
                write!(formatter, "invalid segment {segment} footer: {reason}")
            }
            Self::ChecksumMismatch {
                segment,
                expected,
                actual,
            } => write!(
                formatter,
                "segment {segment} checksum mismatch: expected {expected:#010x}, computed {actual:#010x}"
            ),
            Self::InvalidRow {
                segment,
                row,
                reason,
            } => write!(
                formatter,
                "invalid bar in segment {segment} row {row}: {reason}"
            ),
            Self::InvalidFlags {
                segment,
                row,
                flags,
            } => write!(
                formatter,
                "invalid flags byte {flags:#04x} in segment {segment} row {row}"
            ),
            Self::RowsNotAscending { segment, row } => write!(
                formatter,
                "timestamps are not strictly ascending at segment {segment} row {row}"
            ),
            Self::DuplicateTime { time } => {
                write!(formatter, "duplicate bar timestamp {time}")
            }
            Self::OutOfOrder { previous, time } => write!(
                formatter,
                "bar timestamp {time} is older than the previous bar {previous}"
            ),
            Self::LimitExceeded(limit) => write!(formatter, "limit exceeded: {limit}"),
        }
    }
}

impl std::error::Error for OchbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for OchbError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Streaming writer for `.ochb` files.
///
/// [`OchbWriter::create`] starts a new file with a valid header; [`OchbWriter::append_segment`]
/// appends one or more immutable segments (large slices are split into segments of at most
/// [`MAX_ROWS_PER_SEGMENT`] rows); [`OchbWriter::finish`] flushes and syncs the file.
/// [`OchbWriter::open_append`] validates an existing file and positions the writer at its end so
/// more segments can be appended.
pub struct OchbWriter {
    file: File,
    segments_written: u64,
    rows_written: u64,
    last_time: Option<Time>,
    bytes_written: u64,
}

impl OchbWriter {
    /// Creates a new `.ochb` file at `path`, truncating any existing file.
    ///
    /// # Errors
    ///
    /// Returns [`OchbError::Io`] when the file cannot be created or the header cannot be written.
    pub fn create(path: &Path) -> Result<Self, OchbError> {
        let mut file = File::create(path)?;
        file.write_all(&build_file_header())?;
        Ok(Self {
            file,
            segments_written: 0,
            rows_written: 0,
            last_time: None,
            bytes_written: HEADER_LEN as u64,
        })
    }

    /// Opens an existing `.ochb` file for appending after validating its complete contents.
    ///
    /// # Errors
    ///
    /// Returns an [`OchbError`] when the file cannot be opened or fails validation; the file is
    /// left untouched in that case.
    pub fn open_append(path: &Path) -> Result<Self, OchbError> {
        let mut file = OpenOptions::new().read(true).write(true).open(path)?;
        let file_len = file.metadata()?.len();
        if file_len > MAX_FILE_BYTES {
            return Err(OchbError::LimitExceeded("file size"));
        }
        let summary = {
            let mut reader = BufReader::new(&mut file);
            scan_ochb(&mut reader, file_len, |_| {})?
        };
        let end = file.seek(SeekFrom::End(0))?;
        if end != summary.bytes_consumed {
            return Err(OchbError::Truncated);
        }
        Ok(Self {
            file,
            segments_written: summary.segments,
            rows_written: summary.rows,
            last_time: summary.last_time,
            bytes_written: end,
        })
    }

    /// Appends `bars` as one or more new segments.
    ///
    /// Bars must be strictly ascending and newer than every bar already written to the file.
    /// An empty slice appends nothing.
    ///
    /// # Errors
    ///
    /// Returns [`OchbError::DuplicateTime`] or [`OchbError::OutOfOrder`] when the input is not
    /// strictly ascending, [`OchbError::LimitExceeded`] when a file limit would be exceeded, or
    /// [`OchbError::Io`] on write failure.
    pub fn append_segment(&mut self, bars: &[ClosedBar]) -> Result<(), OchbError> {
        if bars.is_empty() {
            return Ok(());
        }
        let mut previous = self.last_time;
        for bar in bars {
            if let Some(previous_time) = previous {
                if bar.time() == previous_time {
                    return Err(OchbError::DuplicateTime { time: bar.time() });
                }
                if bar.time() < previous_time {
                    return Err(OchbError::OutOfOrder {
                        previous: previous_time,
                        time: bar.time(),
                    });
                }
            }
            previous = Some(bar.time());
        }
        for chunk in bars.chunks(MAX_ROWS_PER_SEGMENT) {
            self.write_chunk(chunk)?;
        }
        Ok(())
    }

    /// Flushes buffered data and syncs the file to disk.
    ///
    /// # Errors
    ///
    /// Returns [`OchbError::Io`] when flushing or syncing fails.
    pub fn finish(mut self) -> Result<(), OchbError> {
        self.file.flush()?;
        self.file.sync_all()?;
        Ok(())
    }

    /// Number of segments written so far.
    pub const fn segments_written(&self) -> u64 {
        self.segments_written
    }

    /// Number of rows written so far.
    pub const fn rows_written(&self) -> u64 {
        self.rows_written
    }

    /// Open time of the newest bar written so far, if any.
    pub const fn last_time(&self) -> Option<Time> {
        self.last_time
    }

    fn write_chunk(&mut self, chunk: &[ClosedBar]) -> Result<(), OchbError> {
        let (Some(first), Some(last)) = (chunk.first(), chunk.last()) else {
            return Ok(());
        };
        let row_count =
            u32::try_from(chunk.len()).map_err(|_| OchbError::LimitExceeded("segment rows"))?;
        let payload_len = (chunk.len() as u64)
            .checked_mul(ROW_BYTES as u64)
            .ok_or(OchbError::LimitExceeded("segment payload"))?;
        let segment_len = (SEGMENT_HEADER_LEN as u64)
            .checked_add(payload_len)
            .and_then(|value| value.checked_add(SEGMENT_FOOTER_LEN as u64))
            .ok_or(OchbError::LimitExceeded("segment size"))?;
        if self.rows_written + u64::from(row_count) > MAX_TOTAL_ROWS {
            return Err(OchbError::LimitExceeded("total rows"));
        }
        if self.segments_written + 1 > MAX_SEGMENTS {
            return Err(OchbError::LimitExceeded("segment count"));
        }
        if self.bytes_written.saturating_add(segment_len) > MAX_FILE_BYTES {
            return Err(OchbError::LimitExceeded("file size"));
        }

        let payload = build_payload(chunk);
        if payload.len() as u64 != payload_len {
            return Err(OchbError::LimitExceeded("segment payload"));
        }
        let payload_crc = crc32(&payload);
        let segment_header = build_segment_header(
            row_count,
            first.time(),
            last.time(),
            payload_len,
            payload_crc,
        );
        let footer = build_footer(segment_len);

        self.file.write_all(&segment_header)?;
        self.file.write_all(&payload)?;
        self.file.write_all(&footer)?;
        self.segments_written += 1;
        self.rows_written += u64::from(row_count);
        self.last_time = Some(last.time());
        self.bytes_written += segment_len;
        Ok(())
    }
}

/// Writes `bars` to a new `.ochb` file at `path`, replacing any existing file.
///
/// Input bars are normalized first (sorted by open time, duplicate timestamps keep the latest
/// occurrence), so the written file always satisfies the strictly ascending unique-time
/// invariant.
///
/// # Errors
///
/// Returns an [`OchbError`] when the file cannot be written or a limit is exceeded.
pub fn write_ochb(path: &Path, bars: &[ClosedBar]) -> Result<(), OchbError> {
    let normalized = normalize_closed_bars(bars.iter().copied());
    let mut writer = OchbWriter::create(path)?;
    writer.append_segment(normalized.bars())?;
    writer.finish()
}

/// Reads and validates every bar stored in an `.ochb` file.
///
/// # Errors
///
/// Returns an [`OchbError`] describing the first corruption, truncation, checksum failure,
/// invalid row or exceeded limit found in the file.
pub fn read_ochb(path: &Path) -> Result<Vec<ClosedBar>, OchbError> {
    let file = File::open(path)?;
    let file_len = file.metadata()?.len();
    if file_len > MAX_FILE_BYTES {
        return Err(OchbError::LimitExceeded("file size"));
    }
    // Bound the initial allocation to one segment's worth of rows: a crafted large file must not
    // trigger a huge allocation before its header, segments and checksums are validated. The
    // vector grows only as validated rows are decoded.
    let initial_capacity = usize::try_from(file_len / ROW_BYTES as u64)
        .unwrap_or(0)
        .min(MAX_ROWS_PER_SEGMENT);
    let mut bars = Vec::with_capacity(initial_capacity);
    let mut reader = BufReader::new(file);
    scan_ochb(&mut reader, file_len, |bar| bars.push(bar))?;
    Ok(bars)
}

struct ScanSummary {
    segments: u64,
    rows: u64,
    last_time: Option<Time>,
    bytes_consumed: u64,
}

fn scan_ochb<R: Read>(
    reader: &mut R,
    file_len: u64,
    mut on_bar: impl FnMut(ClosedBar),
) -> Result<ScanSummary, OchbError> {
    let mut header = [0u8; HEADER_LEN];
    if !read_exact_or_eof(reader, &mut header)? {
        return Err(OchbError::Truncated);
    }
    validate_file_header(&header)?;
    let mut offset = HEADER_LEN as u64;
    let mut segments = 0u64;
    let mut rows = 0u64;
    let mut last_time: Option<Time> = None;

    loop {
        let mut segment_header = [0u8; SEGMENT_HEADER_LEN];
        if !read_exact_or_eof(reader, &mut segment_header)? {
            break;
        }
        let segment = segments;
        let fields = parse_segment_header(&segment_header, segment)?;
        if fields.row_count == 0 || fields.row_count as usize > MAX_ROWS_PER_SEGMENT {
            return Err(OchbError::BadSegmentHeader {
                segment,
                reason: "row count",
            });
        }
        let expected_payload_len = u64::from(fields.row_count)
            .checked_mul(ROW_BYTES as u64)
            .ok_or(OchbError::BadSegmentHeader {
                segment,
                reason: "payload length",
            })?;
        if fields.payload_len != expected_payload_len {
            return Err(OchbError::BadSegmentHeader {
                segment,
                reason: "payload length",
            });
        }
        let segment_len = (SEGMENT_HEADER_LEN as u64)
            .checked_add(fields.payload_len)
            .and_then(|value| value.checked_add(SEGMENT_FOOTER_LEN as u64))
            .ok_or(OchbError::BadSegmentHeader {
                segment,
                reason: "segment length",
            })?;
        if offset.saturating_add(segment_len) > file_len {
            return Err(OchbError::Truncated);
        }
        if offset.saturating_add(segment_len) > MAX_FILE_BYTES {
            return Err(OchbError::LimitExceeded("file size"));
        }
        if segments + 1 > MAX_SEGMENTS {
            return Err(OchbError::LimitExceeded("segment count"));
        }
        if rows + u64::from(fields.row_count) > MAX_TOTAL_ROWS {
            return Err(OchbError::LimitExceeded("total rows"));
        }

        let payload_len = usize::try_from(fields.payload_len)
            .map_err(|_| OchbError::LimitExceeded("segment payload"))?;
        let mut payload = vec![0u8; payload_len];
        read_full(reader, &mut payload)?;
        let actual_crc = crc32(&payload);
        if actual_crc != fields.payload_crc {
            return Err(OchbError::ChecksumMismatch {
                segment,
                expected: fields.payload_crc,
                actual: actual_crc,
            });
        }
        let mut footer = [0u8; SEGMENT_FOOTER_LEN];
        read_full(reader, &mut footer)?;
        validate_footer(&footer, segment, segment_len)?;

        decode_rows(&payload, segment, fields, &mut last_time, &mut on_bar)?;

        segments += 1;
        rows += u64::from(fields.row_count);
        offset += segment_len;
    }

    Ok(ScanSummary {
        segments,
        rows,
        last_time,
        bytes_consumed: offset,
    })
}

#[derive(Clone, Copy)]
struct SegmentFields {
    row_count: u32,
    first_time: Time,
    last_time: Time,
    payload_len: u64,
    payload_crc: u32,
}

fn validate_file_header(header: &[u8; HEADER_LEN]) -> Result<(), OchbError> {
    if header.get(0..8) != Some(MAGIC.as_slice()) {
        return Err(OchbError::BadMagic);
    }
    let version = read_u16(header, 8).ok_or(OchbError::BadHeader("version"))?;
    if version != OCHB_FORMAT_VERSION {
        return Err(OchbError::UnsupportedVersion { found: version });
    }
    let header_len = read_u16(header, 10).ok_or(OchbError::BadHeader("header length"))?;
    if usize::from(header_len) != HEADER_LEN {
        return Err(OchbError::BadHeader("header length"));
    }
    let flags = read_u32(header, 12).ok_or(OchbError::BadHeader("flags"))?;
    if flags != 0 {
        return Err(OchbError::BadHeader("flags"));
    }
    if header
        .get(16..60)
        .is_none_or(|bytes| bytes.iter().any(|&byte| byte != 0))
    {
        return Err(OchbError::BadHeader("reserved bytes"));
    }
    let stored_crc = read_u32(header, 60).ok_or(OchbError::BadHeader("checksum"))?;
    let computed = header.get(..60).map(crc32).unwrap_or(0);
    if stored_crc != computed {
        return Err(OchbError::BadHeader("checksum"));
    }
    Ok(())
}

fn parse_segment_header(
    header: &[u8; SEGMENT_HEADER_LEN],
    segment: u64,
) -> Result<SegmentFields, OchbError> {
    let fail = |reason: &'static str| OchbError::BadSegmentHeader { segment, reason };
    if header.get(0..4) != Some(SEGMENT_MAGIC.as_slice()) {
        return Err(fail("magic"));
    }
    let flags = read_u32(header, 4).ok_or_else(|| fail("flags"))?;
    if flags != 0 {
        return Err(fail("flags"));
    }
    let row_count = read_u32(header, 8).ok_or_else(|| fail("row count"))?;
    let column_count = read_u16(header, 12).ok_or_else(|| fail("column count"))?;
    if column_count != COLUMN_COUNT {
        return Err(fail("column count"));
    }
    let reserved = read_u16(header, 14).ok_or_else(|| fail("reserved bytes"))?;
    if reserved != 0 {
        return Err(fail("reserved bytes"));
    }
    let first_time = read_i64(header, 16).ok_or_else(|| fail("first time"))?;
    let last_time = read_i64(header, 24).ok_or_else(|| fail("last time"))?;
    let payload_len = read_u64(header, 32).ok_or_else(|| fail("payload length"))?;
    let payload_crc = read_u32(header, 40).ok_or_else(|| fail("payload checksum"))?;
    let stored_crc = read_u32(header, 44).ok_or_else(|| fail("header checksum"))?;
    let computed = header.get(..44).map(crc32).unwrap_or(0);
    if stored_crc != computed {
        return Err(fail("header checksum"));
    }
    if first_time > last_time {
        return Err(fail("time range"));
    }
    Ok(SegmentFields {
        row_count,
        first_time,
        last_time,
        payload_len,
        payload_crc,
    })
}

fn validate_footer(
    footer: &[u8; SEGMENT_FOOTER_LEN],
    segment: u64,
    expected_segment_len: u64,
) -> Result<(), OchbError> {
    let fail = |reason: &'static str| OchbError::BadSegmentFooter { segment, reason };
    if footer.get(0..4) != Some(FOOTER_MAGIC.as_slice()) {
        return Err(fail("magic"));
    }
    let segment_len = read_u64(footer, 4).ok_or_else(|| fail("segment length"))?;
    if segment_len != expected_segment_len {
        return Err(fail("segment length"));
    }
    let stored_crc = read_u32(footer, 12).ok_or_else(|| fail("checksum"))?;
    let computed = footer.get(..12).map(crc32).unwrap_or(0);
    if stored_crc != computed {
        return Err(fail("checksum"));
    }
    Ok(())
}

fn decode_rows(
    payload: &[u8],
    segment: u64,
    fields: SegmentFields,
    last_time: &mut Option<Time>,
    on_bar: &mut impl FnMut(ClosedBar),
) -> Result<(), OchbError> {
    let layout_error = || OchbError::BadSegmentHeader {
        segment,
        reason: "column layout",
    };
    let row_count = fields.row_count as usize;
    let values_len = row_count.checked_mul(8).ok_or_else(layout_error)?;
    let (time_col, rest) = payload
        .split_at_checked(values_len)
        .ok_or_else(layout_error)?;
    let (open_col, rest) = rest.split_at_checked(values_len).ok_or_else(layout_error)?;
    let (high_col, rest) = rest.split_at_checked(values_len).ok_or_else(layout_error)?;
    let (low_col, rest) = rest.split_at_checked(values_len).ok_or_else(layout_error)?;
    let (close_col, rest) = rest.split_at_checked(values_len).ok_or_else(layout_error)?;
    let (volume_col, rest) = rest.split_at_checked(values_len).ok_or_else(layout_error)?;
    let (flags_col, trailing) = rest.split_at_checked(row_count).ok_or_else(layout_error)?;
    if !trailing.is_empty() {
        return Err(layout_error());
    }

    let mut times = i64_column(time_col);
    let mut opens = f64_column(open_col);
    let mut highs = f64_column(high_col);
    let mut lows = f64_column(low_col);
    let mut closes = f64_column(close_col);
    let mut volumes = f64_column(volume_col);
    let mut flags = flags_col.iter();

    let mut first_decoded: Option<Time> = None;
    let mut previous: Option<Time> = None;
    for row in 0..row_count {
        let time = times.next().flatten().ok_or_else(layout_error)?;
        let open = opens.next().flatten().ok_or_else(layout_error)?;
        let high = highs.next().flatten().ok_or_else(layout_error)?;
        let low = lows.next().flatten().ok_or_else(layout_error)?;
        let close = closes.next().flatten().ok_or_else(layout_error)?;
        let volume = volumes.next().flatten().ok_or_else(layout_error)?;
        let flag = *flags.next().ok_or_else(layout_error)?;
        if flag != FLAG_CLOSED {
            return Err(OchbError::InvalidFlags {
                segment,
                row,
                flags: flag,
            });
        }
        let bar = ClosedBar::new(time, open, high, low, close, volume).map_err(|reason| {
            OchbError::InvalidRow {
                segment,
                row,
                reason,
            }
        })?;
        if first_decoded.is_none() {
            first_decoded = Some(time);
            if time != fields.first_time {
                return Err(OchbError::BadSegmentHeader {
                    segment,
                    reason: "first time",
                });
            }
        }
        if let Some(previous_time) = previous {
            if time <= previous_time {
                return Err(OchbError::RowsNotAscending { segment, row });
            }
        } else if let Some(last) = *last_time
            && time <= last
        {
            return Err(OchbError::RowsNotAscending { segment, row });
        }
        previous = Some(time);
        on_bar(bar);
    }
    if previous != Some(fields.last_time) {
        return Err(OchbError::BadSegmentHeader {
            segment,
            reason: "last time",
        });
    }
    *last_time = previous;
    Ok(())
}

fn build_file_header() -> [u8; HEADER_LEN] {
    let mut header = [0u8; HEADER_LEN];
    header[0..8].copy_from_slice(MAGIC);
    header[8..10].copy_from_slice(&OCHB_FORMAT_VERSION.to_le_bytes());
    header[10..12].copy_from_slice(&(HEADER_LEN as u16).to_le_bytes());
    let checksum = crc32(&header[..60]);
    header[60..64].copy_from_slice(&checksum.to_le_bytes());
    header
}

fn build_segment_header(
    row_count: u32,
    first_time: Time,
    last_time: Time,
    payload_len: u64,
    payload_crc: u32,
) -> [u8; SEGMENT_HEADER_LEN] {
    let mut header = [0u8; SEGMENT_HEADER_LEN];
    header[0..4].copy_from_slice(SEGMENT_MAGIC);
    header[8..12].copy_from_slice(&row_count.to_le_bytes());
    header[12..14].copy_from_slice(&COLUMN_COUNT.to_le_bytes());
    header[16..24].copy_from_slice(&first_time.to_le_bytes());
    header[24..32].copy_from_slice(&last_time.to_le_bytes());
    header[32..40].copy_from_slice(&payload_len.to_le_bytes());
    header[40..44].copy_from_slice(&payload_crc.to_le_bytes());
    let checksum = crc32(&header[..44]);
    header[44..48].copy_from_slice(&checksum.to_le_bytes());
    header
}

fn build_footer(segment_len: u64) -> [u8; SEGMENT_FOOTER_LEN] {
    let mut footer = [0u8; SEGMENT_FOOTER_LEN];
    footer[0..4].copy_from_slice(FOOTER_MAGIC);
    footer[4..12].copy_from_slice(&segment_len.to_le_bytes());
    let checksum = crc32(&footer[..12]);
    footer[12..16].copy_from_slice(&checksum.to_le_bytes());
    footer
}

fn build_payload(chunk: &[ClosedBar]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(chunk.len() * ROW_BYTES);
    for bar in chunk {
        payload.extend_from_slice(&bar.time().to_le_bytes());
    }
    for bar in chunk {
        payload.extend_from_slice(&bar.open().to_le_bytes());
    }
    for bar in chunk {
        payload.extend_from_slice(&bar.high().to_le_bytes());
    }
    for bar in chunk {
        payload.extend_from_slice(&bar.low().to_le_bytes());
    }
    for bar in chunk {
        payload.extend_from_slice(&bar.close().to_le_bytes());
    }
    for bar in chunk {
        payload.extend_from_slice(&bar.volume().to_le_bytes());
    }
    payload.extend(std::iter::repeat_n(FLAG_CLOSED, chunk.len()));
    payload
}

fn i64_column(bytes: &[u8]) -> impl Iterator<Item = Option<i64>> + '_ {
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|chunk| Some(i64::from_le_bytes(*chunk)))
}

fn f64_column(bytes: &[u8]) -> impl Iterator<Item = Option<f64>> + '_ {
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|chunk| Some(f64::from_le_bytes(*chunk)))
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    <[u8; 2]>::try_from(slice).ok().map(u16::from_le_bytes)
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    <[u8; 4]>::try_from(slice).ok().map(u32::from_le_bytes)
}

fn read_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice = bytes.get(offset..offset.checked_add(8)?)?;
    <[u8; 8]>::try_from(slice).ok().map(u64::from_le_bytes)
}

fn read_i64(bytes: &[u8], offset: usize) -> Option<i64> {
    let slice = bytes.get(offset..offset.checked_add(8)?)?;
    <[u8; 8]>::try_from(slice).ok().map(i64::from_le_bytes)
}

fn read_exact_or_eof<R: Read>(reader: &mut R, buffer: &mut [u8]) -> Result<bool, OchbError> {
    let mut filled = 0usize;
    while filled < buffer.len() {
        let Some(target) = buffer.get_mut(filled..) else {
            return Err(OchbError::Truncated);
        };
        match reader.read(target) {
            Ok(0) => {
                return if filled == 0 {
                    Ok(false)
                } else {
                    Err(OchbError::Truncated)
                };
            }
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(OchbError::Io(error)),
        }
    }
    Ok(true)
}

fn read_full<R: Read>(reader: &mut R, buffer: &mut [u8]) -> Result<(), OchbError> {
    reader.read_exact(buffer).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            OchbError::Truncated
        } else {
            OchbError::Io(error)
        }
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use ochart_core::Timeframe;

    use super::*;

    struct TempFile {
        path: PathBuf,
    }

    impl TempFile {
        fn new(name: &str) -> Self {
            let mut path = std::env::temp_dir();
            path.push(format!("ochart-ochb-{}-{name}.ochb", std::process::id()));
            let _ = fs::remove_file(&path);
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn bytes(&self) -> Vec<u8> {
            fs::read(&self.path).expect("read temp file")
        }

        fn write_bytes(&self, bytes: &[u8]) {
            fs::write(&self.path, bytes).expect("write temp file");
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
        }
    }

    fn bars(count: i64) -> Vec<ClosedBar> {
        (0..count)
            .map(|index| {
                let base = 100.0 + index as f64 * 0.25;
                ClosedBar::new(
                    index * 60_000,
                    base,
                    base + 1.5,
                    base - 0.75,
                    base + 0.5,
                    1_000.0 + index as f64,
                )
                .expect("valid bar")
            })
            .collect()
    }

    #[test]
    fn round_trip_preserves_bars_exactly() {
        let file = TempFile::new("roundtrip");
        let input = bars(100);
        write_ochb(file.path(), &input).expect("write");
        let output = read_ochb(file.path()).expect("read");
        assert_eq!(output, input);
    }

    #[test]
    fn empty_file_round_trips() {
        let file = TempFile::new("empty");
        write_ochb(file.path(), &[]).expect("write");
        assert_eq!(file.bytes().len(), HEADER_LEN);
        assert!(read_ochb(file.path()).expect("read").is_empty());
    }

    #[test]
    fn extreme_finite_values_and_negative_times_round_trip() {
        let file = TempFile::new("extreme");
        let input = vec![
            ClosedBar::new(i64::MIN + 5, 1e-300, 1e300, 0.0, 1e-300, 0.0).expect("bar"),
            ClosedBar::new(-1, -5.5, -1.0, -9.25, -2.0, 123.456).expect("bar"),
            ClosedBar::new(i64::MAX - 5, 1.0, 2.0, 0.5, 1.5, 1.0).expect("bar"),
        ];
        write_ochb(file.path(), &input).expect("write");
        assert_eq!(read_ochb(file.path()).expect("read"), input);
    }

    #[test]
    fn write_ochb_normalizes_unsorted_and_duplicate_input() {
        let file = TempFile::new("normalize");
        let input = vec![
            ClosedBar::new(120_000, 10.0, 12.0, 9.0, 11.0, 1.0).expect("bar"),
            ClosedBar::new(0, 10.0, 12.0, 9.0, 11.0, 1.0).expect("bar"),
            ClosedBar::new(60_000, 10.0, 12.0, 9.0, 11.0, 1.0).expect("bar"),
            ClosedBar::new(0, 20.0, 22.0, 19.0, 21.0, 2.0).expect("bar"),
        ];
        write_ochb(file.path(), &input).expect("write");
        let output = read_ochb(file.path()).expect("read");
        let times: Vec<i64> = output.iter().map(ClosedBar::time).collect();
        assert_eq!(times, vec![0, 60_000, 120_000]);
        assert_eq!(output[0].close(), 21.0);
    }

    #[test]
    fn large_input_is_split_into_bounded_segments() {
        let file = TempFile::new("segments");
        let count = MAX_ROWS_PER_SEGMENT as i64 + 100;
        let input = bars(count);
        let mut writer = OchbWriter::create(file.path()).expect("create");
        writer.append_segment(&input[..10]).expect("append first");
        writer.append_segment(&input[10..]).expect("append rest");
        assert_eq!(writer.segments_written(), 3);
        assert_eq!(writer.rows_written(), count as u64);
        assert_eq!(writer.last_time(), input.last().map(ClosedBar::time));
        writer.finish().expect("finish");
        let output = read_ochb(file.path()).expect("read");
        assert_eq!(output.len(), input.len());
        assert_eq!(output, input);
    }

    #[test]
    fn open_append_adds_segments_after_validating_the_file() {
        let file = TempFile::new("open-append");
        let first = bars(20);
        write_ochb(file.path(), &first).expect("write");
        let second: Vec<ClosedBar> = (20..35)
            .map(|index| {
                let base = 200.0 + index as f64;
                ClosedBar::new(index * 60_000, base, base + 1.0, base - 1.0, base, 5.0)
                    .expect("bar")
            })
            .collect();
        let mut writer = OchbWriter::open_append(file.path()).expect("open append");
        assert_eq!(writer.segments_written(), 1);
        assert_eq!(writer.rows_written(), 20);
        assert_eq!(writer.last_time(), Some(19 * 60_000));
        writer.append_segment(&second).expect("append");
        writer.finish().expect("finish");
        let output = read_ochb(file.path()).expect("read");
        assert_eq!(output.len(), 35);
        assert_eq!(&output[..20], first.as_slice());
        assert_eq!(&output[20..], second.as_slice());
    }

    #[test]
    fn append_rejects_duplicate_or_out_of_order_bars() {
        let file = TempFile::new("append-order");
        let mut writer = OchbWriter::create(file.path()).expect("create");
        let first = bars(5);
        writer.append_segment(&first).expect("append");
        let duplicate = ClosedBar::new(4 * 60_000, 1.0, 2.0, 0.5, 1.5, 1.0).expect("bar");
        assert!(matches!(
            writer.append_segment(&[duplicate]),
            Err(OchbError::DuplicateTime { time }) if time == 4 * 60_000
        ));
        let older = ClosedBar::new(3 * 60_000, 1.0, 2.0, 0.5, 1.5, 1.0).expect("bar");
        assert!(matches!(
            writer.append_segment(&[older]),
            Err(OchbError::OutOfOrder { previous, time }) if previous == 4 * 60_000 && time == 3 * 60_000
        ));
        let unsorted = vec![
            ClosedBar::new(6 * 60_000, 1.0, 2.0, 0.5, 1.5, 1.0).expect("bar"),
            ClosedBar::new(5 * 60_000, 1.0, 2.0, 0.5, 1.5, 1.0).expect("bar"),
        ];
        assert!(matches!(
            writer.append_segment(&unsorted),
            Err(OchbError::OutOfOrder { .. })
        ));
        // Empty appends are allowed and do not change state.
        writer.append_segment(&[]).expect("empty append");
        assert_eq!(writer.segments_written(), 1);
        writer.finish().expect("finish");
        assert_eq!(read_ochb(file.path()).expect("read"), first);
    }

    #[test]
    fn open_append_rejects_corrupt_files() {
        let file = TempFile::new("open-append-corrupt");
        write_ochb(file.path(), &bars(3)).expect("write");
        let mut bytes = file.bytes();
        bytes[0] ^= 0xFF;
        file.write_bytes(&bytes);
        assert!(matches!(
            OchbWriter::open_append(file.path()),
            Err(OchbError::BadMagic)
        ));
    }

    #[test]
    fn missing_file_reports_io_error() {
        let file = TempFile::new("missing");
        assert!(matches!(read_ochb(file.path()), Err(OchbError::Io(_))));
        assert!(matches!(
            OchbWriter::open_append(file.path()),
            Err(OchbError::Io(_))
        ));
    }

    #[test]
    fn header_corruption_is_detected() {
        let file = TempFile::new("header-corrupt");
        write_ochb(file.path(), &bars(2)).expect("write");
        let original = file.bytes();

        // Bad magic.
        let mut bytes = original.clone();
        bytes[0] = b'X';
        file.write_bytes(&bytes);
        assert!(matches!(read_ochb(file.path()), Err(OchbError::BadMagic)));

        // Unsupported version (recompute nothing: version is checked before the CRC).
        let mut bytes = original.clone();
        bytes[8..10].copy_from_slice(&2u16.to_le_bytes());
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::UnsupportedVersion { found: 2 })
        ));

        // Header checksum mismatch on a flipped reserved byte.
        let mut bytes = original.clone();
        bytes[20] = 1;
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::BadHeader(_))
        ));

        // Header checksum mismatch on a flipped checksum byte.
        let mut bytes = original.clone();
        bytes[60] ^= 0x01;
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::BadHeader("checksum"))
        ));
    }

    #[test]
    fn truncation_at_every_boundary_is_detected() {
        let file = TempFile::new("truncated");
        write_ochb(file.path(), &bars(10)).expect("write");
        let original = file.bytes();
        // A header-only file is the valid representation of an empty dataset.
        file.write_bytes(&original[..HEADER_LEN]);
        assert!(read_ochb(file.path()).expect("header only").is_empty());
        for length in [
            0,
            1,
            32,
            HEADER_LEN - 1,
            HEADER_LEN + 1,
            HEADER_LEN + SEGMENT_HEADER_LEN - 1,
            HEADER_LEN + SEGMENT_HEADER_LEN + 10,
            original.len() - SEGMENT_FOOTER_LEN - 1,
            original.len() - 1,
        ] {
            file.write_bytes(&original[..length]);
            let error = read_ochb(file.path()).expect_err("truncated file must fail");
            assert!(
                matches!(error, OchbError::Truncated),
                "length {length}: unexpected error {error:?}"
            );
        }
        // The complete file still reads.
        file.write_bytes(&original);
        assert_eq!(read_ochb(file.path()).expect("read").len(), 10);
    }

    #[test]
    fn payload_and_footer_corruption_is_detected() {
        let file = TempFile::new("payload-corrupt");
        write_ochb(file.path(), &bars(10)).expect("write");
        let original = file.bytes();
        let payload_start = HEADER_LEN + SEGMENT_HEADER_LEN;

        let mut bytes = original.clone();
        bytes[payload_start + 3] ^= 0x01;
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::ChecksumMismatch { segment: 0, .. })
        ));

        let footer_start = original.len() - SEGMENT_FOOTER_LEN;
        let mut bytes = original.clone();
        bytes[footer_start + 5] ^= 0x01;
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::BadSegmentFooter { segment: 0, .. })
        ));

        let mut bytes = original.clone();
        bytes[HEADER_LEN + 10] ^= 0x01;
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::BadSegmentHeader { segment: 0, .. })
        ));

        // Garbage appended after a valid segment is parsed as a malformed next segment.
        let mut bytes = original.clone();
        bytes.extend_from_slice(b"garbage-garbage-garbage-garbage-garbage-garbage-garbage!");
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::BadSegmentHeader { segment: 1, .. })
        ));
    }

    /// Rewrites the payload CRC, footer length/CRC and segment header CRC after the payload has
    /// been modified in place, producing a structurally valid but semantically corrupt file.
    fn reseal_segment(bytes: &mut [u8]) {
        let segment_start = HEADER_LEN;
        let payload_len = read_u64(bytes, segment_start + 32).expect("payload len") as usize;
        let payload_start = segment_start + SEGMENT_HEADER_LEN;
        let payload = &bytes[payload_start..payload_start + payload_len];
        let payload_crc = crc32(payload);
        bytes[segment_start + 40..segment_start + 44].copy_from_slice(&payload_crc.to_le_bytes());
        let header_crc = crc32(&bytes[segment_start..segment_start + 44]);
        bytes[segment_start + 44..segment_start + 48].copy_from_slice(&header_crc.to_le_bytes());
        let segment_len = (SEGMENT_HEADER_LEN + payload_len + SEGMENT_FOOTER_LEN) as u64;
        let footer_start = payload_start + payload_len;
        bytes[footer_start + 4..footer_start + 12].copy_from_slice(&segment_len.to_le_bytes());
        let footer_crc = crc32(&bytes[footer_start..footer_start + 12]);
        bytes[footer_start + 12..footer_start + 16].copy_from_slice(&footer_crc.to_le_bytes());
    }

    #[test]
    fn crafted_payload_with_valid_checksums_is_still_validated_row_by_row() {
        let file = TempFile::new("crafted");
        write_ochb(file.path(), &bars(4)).expect("write");
        let original = file.bytes();
        let payload_start = HEADER_LEN + SEGMENT_HEADER_LEN;

        // Non-finite close value (NaN) in row 2.
        let mut bytes = original.clone();
        let close_col = payload_start + 4 * 8 * 4 + 2 * 8;
        bytes[close_col..close_col + 8].copy_from_slice(&f64::NAN.to_le_bytes());
        reseal_segment(&mut bytes);
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::InvalidRow {
                segment: 0,
                row: 2,
                reason: BarError::NonFinite("close")
            })
        ));

        // Inconsistent OHLC range in row 1.
        let mut bytes = original.clone();
        let high_col = payload_start + 5 * 8;
        bytes[high_col..high_col + 8].copy_from_slice(&0.0f64.to_le_bytes());
        reseal_segment(&mut bytes);
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::InvalidRow {
                segment: 0,
                row: 1,
                reason: BarError::InconsistentRange
            })
        ));

        // Unknown flags byte in row 0.
        let mut bytes = original.clone();
        let flags_start = payload_start + 4 * 8 * 6;
        bytes[flags_start] = 0x00;
        reseal_segment(&mut bytes);
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::InvalidFlags {
                segment: 0,
                row: 0,
                flags: 0
            })
        ));

        // Non-ascending timestamps (duplicate time in row 3).
        let mut bytes = original.clone();
        let time_col = payload_start + 3 * 8;
        let duplicated = read_i64(&original, payload_start).expect("time");
        bytes[time_col..time_col + 8].copy_from_slice(&duplicated.to_le_bytes());
        reseal_segment(&mut bytes);
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::RowsNotAscending { segment: 0, row: 3 })
        ));
    }

    #[test]
    fn crafted_segment_header_fields_are_validated() {
        let file = TempFile::new("header-fields");
        write_ochb(file.path(), &bars(4)).expect("write");
        let original = file.bytes();

        // Zero row count with matching payload length.
        let mut bytes = original.clone();
        bytes[HEADER_LEN + 8..HEADER_LEN + 12].copy_from_slice(&0u32.to_le_bytes());
        bytes[HEADER_LEN + 32..HEADER_LEN + 40].copy_from_slice(&0u64.to_le_bytes());
        let header_crc = crc32(&bytes[HEADER_LEN..HEADER_LEN + 44]);
        bytes[HEADER_LEN + 44..HEADER_LEN + 48].copy_from_slice(&header_crc.to_le_bytes());
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::BadSegmentHeader {
                segment: 0,
                reason: "row count"
            })
        ));

        // Row count above the per-segment limit.
        let mut bytes = original.clone();
        bytes[HEADER_LEN + 8..HEADER_LEN + 12]
            .copy_from_slice(&((MAX_ROWS_PER_SEGMENT as u32) + 1).to_le_bytes());
        let header_crc = crc32(&bytes[HEADER_LEN..HEADER_LEN + 44]);
        bytes[HEADER_LEN + 44..HEADER_LEN + 48].copy_from_slice(&header_crc.to_le_bytes());
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::BadSegmentHeader {
                segment: 0,
                reason: "row count"
            })
        ));

        // Payload length disagreeing with the row count.
        let mut bytes = original.clone();
        bytes[HEADER_LEN + 32..HEADER_LEN + 40].copy_from_slice(&1u64.to_le_bytes());
        let header_crc = crc32(&bytes[HEADER_LEN..HEADER_LEN + 44]);
        bytes[HEADER_LEN + 44..HEADER_LEN + 48].copy_from_slice(&header_crc.to_le_bytes());
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::BadSegmentHeader {
                segment: 0,
                reason: "payload length"
            })
        ));

        // First-time header field disagreeing with the first decoded row.
        let mut bytes = original.clone();
        bytes[HEADER_LEN + 16..HEADER_LEN + 24].copy_from_slice(&(-1i64).to_le_bytes());
        let header_crc = crc32(&bytes[HEADER_LEN..HEADER_LEN + 44]);
        bytes[HEADER_LEN + 44..HEADER_LEN + 48].copy_from_slice(&header_crc.to_le_bytes());
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::BadSegmentHeader {
                segment: 0,
                reason: "first time"
            })
        ));

        // Wrong column count.
        let mut bytes = original.clone();
        bytes[HEADER_LEN + 12..HEADER_LEN + 14].copy_from_slice(&6u16.to_le_bytes());
        let header_crc = crc32(&bytes[HEADER_LEN..HEADER_LEN + 44]);
        bytes[HEADER_LEN + 44..HEADER_LEN + 48].copy_from_slice(&header_crc.to_le_bytes());
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::BadSegmentHeader {
                segment: 0,
                reason: "column count"
            })
        ));
    }

    fn reseal_segment_header(bytes: &mut [u8]) {
        let header_crc = crc32(&bytes[HEADER_LEN..HEADER_LEN + 44]);
        bytes[HEADER_LEN + 44..HEADER_LEN + 48].copy_from_slice(&header_crc.to_le_bytes());
    }

    #[test]
    fn absurd_declared_sizes_are_rejected_before_allocation() {
        let file = TempFile::new("absurd");
        write_ochb(file.path(), &bars(2)).expect("write");
        let original = file.bytes();

        // Row count above the per-segment limit with a matching giant payload length.
        let mut bytes = original.clone();
        bytes[HEADER_LEN + 8..HEADER_LEN + 12].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        bytes[HEADER_LEN + 32..HEADER_LEN + 40].copy_from_slice(&u64::MAX.to_le_bytes());
        reseal_segment_header(&mut bytes);
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::BadSegmentHeader {
                segment: 0,
                reason: "row count"
            })
        ));

        // Payload length that disagrees with the row count (and would overflow arithmetic).
        let mut bytes = original.clone();
        bytes[HEADER_LEN + 32..HEADER_LEN + 40].copy_from_slice(&u64::MAX.to_le_bytes());
        reseal_segment_header(&mut bytes);
        file.write_bytes(&bytes);
        assert!(matches!(
            read_ochb(file.path()),
            Err(OchbError::BadSegmentHeader {
                segment: 0,
                reason: "payload length"
            })
        ));

        // A large but valid segment declaration whose bytes are missing is a truncation, not a
        // huge allocation.
        let mut bytes = original.clone();
        bytes[HEADER_LEN + 8..HEADER_LEN + 12].copy_from_slice(&1000u32.to_le_bytes());
        bytes[HEADER_LEN + 32..HEADER_LEN + 40]
            .copy_from_slice(&(1000u64 * ROW_BYTES as u64).to_le_bytes());
        reseal_segment_header(&mut bytes);
        file.write_bytes(&bytes);
        assert!(matches!(read_ochb(file.path()), Err(OchbError::Truncated)));
    }

    #[test]
    fn format_constants_are_consistent() {
        assert_eq!(ROW_BYTES, 6 * 8 + 1);
        assert_eq!(HEADER_LEN, 64);
        assert_eq!(SEGMENT_HEADER_LEN, 48);
        assert_eq!(SEGMENT_FOOTER_LEN, 16);
        // The segment size used by the writer matches what the reader expects.
        let file = TempFile::new("sizes");
        let input = bars(3);
        write_ochb(file.path(), &input).expect("write");
        let bytes = file.bytes();
        assert_eq!(
            bytes.len(),
            HEADER_LEN + SEGMENT_HEADER_LEN + 3 * ROW_BYTES + SEGMENT_FOOTER_LEN
        );
    }

    #[test]
    fn timeframe_bars_are_agnostic_to_the_file_format() {
        // The format stores raw timestamps; any timeframe-aligned series round-trips.
        let file = TempFile::new("timeframes");
        let duration = Timeframe::H4.duration_ms().expect("4 hours");
        let input: Vec<ClosedBar> = (0..12)
            .map(|index| ClosedBar::new(index * duration, 10.0, 11.0, 9.0, 10.5, 1.0).expect("bar"))
            .collect();
        write_ochb(file.path(), &input).expect("write");
        assert_eq!(read_ochb(file.path()).expect("read"), input);
    }
}
