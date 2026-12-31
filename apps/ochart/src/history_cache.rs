//! Persistent + in-memory closed-history cache for live venue panes (issue #57).
//!
//! Cached closed bars let a live pane paint its last known history immediately on a revisit or
//! after an app restart while the network refresh and WebSocket run. The cached bars are shown
//! with an explicit CONNECTING/RECONNECTING feed state (never LIVE) until the fresh history
//! arrives; a failed refresh keeps them visible as OFFLINE with Retry. Forming bars are never
//! cached: the WebSocket and history refresh supply the provisional candle.
//!
//! Policy (all bounds are compile-time constants):
//! - TTL: [`HISTORY_CACHE_TTL_MS`] (24 h) against the app clock; expired entries are ignored on
//!   read and removed by the cache writer.
//! - Per-series cap: the newest [`MAX_CACHED_BARS`] closed bars are stored.
//! - Storage bounds: at most [`MAX_CACHE_ENTRIES`] files, each at most
//!   [`MAX_CACHE_FILE_BYTES`] bytes and [`MAX_CACHE_TOTAL_BYTES`] in total; the oldest files are
//!   evicted first.
//! - Location: `<workspace_dir>/live-cache/live-<fnv1a64(key)>.cache`, plain tab-separated text
//!   with a versioned header (v2 carries venue, market type, symbol, expiry and timeframe;
//!   legacy v1 spot-only files load as Spot); workspace and dataset store files are never touched.
//! - All disk writes (formatting, temp file, `sync_all`, rename, eviction) run on one background
//!   writer thread with a bounded-throttled per-series save interval
//!   ([`CACHE_SAVE_MIN_INTERVAL_MS`]); the UI thread only updates the small in-memory map.
//! - Validation: files are size-checked, parsed strictly (header, timeframe alignment, ascending
//!   times, finite OHLCV through `ClosedBar::new`), and their file name must match the hash of
//!   the stored series key. Corrupt/oversized/mismatched files are ignored, quarantined as
//!   `.corrupt` and reported as a visible load warning; they never crash or block the app.
//! - Hidden `.live-*.cache.tmp.*` leftovers from an interrupted write are removed on load.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use ochart_core::{ClosedBar, Expiry, MarketType, SeriesKey, Timeframe};

/// Subdirectory of the workspace directory holding live history cache files.
pub const HISTORY_CACHE_SUBDIR: &str = "live-cache";
/// Maximum age of a cached history entry before it is ignored and evicted, in milliseconds.
pub const HISTORY_CACHE_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// Maximum number of cached series files kept on disk and in memory.
pub const MAX_CACHE_ENTRIES: usize = 48;
/// Maximum closed bars stored per series (the newest bars are kept).
pub const MAX_CACHED_BARS: usize = 2_000;
/// Maximum accepted cache file size in bytes.
pub const MAX_CACHE_FILE_BYTES: u64 = 1_024 * 1024;
/// Maximum total size of all cache files in bytes before the oldest are evicted.
pub const MAX_CACHE_TOTAL_BYTES: u64 = 12 * 1024 * 1024;
/// Minimum interval between throttled disk saves of the same series, in milliseconds.
pub const CACHE_SAVE_MIN_INTERVAL_MS: i64 = 2_000;

const CACHE_HEADER_TAG: &str = "ochart-live-history-cache";
/// v1: 7 fields (spot only); v2: 9 fields with market type and expiry.
const CACHE_FORMAT_VERSION: &str = "v2";
const CACHE_V1_FORMAT_VERSION: &str = "v1";
const CACHE_V1_HEADER_FIELDS: usize = 7;
const CACHE_HEADER_FIELDS: usize = 9;
const CACHE_ROW_FIELDS: usize = 6;
const CACHE_EXTENSION: &str = "cache";
const TEMP_PREFIX: &str = ".live-";

/// Directory holding live history cache files for a workspace directory.
pub fn cache_dir(workspace_dir: &Path) -> PathBuf {
    workspace_dir.join(HISTORY_CACHE_SUBDIR)
}

/// Canonical in-memory key text for a series, including market type and expiry.
///
/// Spot and perpetual contracts with the same venue/symbol/timeframe, and dated futures with
/// distinct expiries, always map to different keys and therefore different cache files.
fn cache_key_text(key: &SeriesKey) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        key.venue().to_ascii_uppercase(),
        key.market_type().id(),
        key.symbol(),
        key.expiry()
            .map_or_else(String::new, |expiry| expiry.to_string()),
        key.timeframe().code()
    )
}

/// Legacy v1 key text used as the on-disk hash for files written before market identity.
fn legacy_cache_key_text(key: &SeriesKey) -> String {
    format!(
        "{}|{}|{}",
        key.venue().to_ascii_uppercase(),
        key.symbol(),
        key.timeframe().code()
    )
}

/// FNV-1a 64-bit hash used for stable, filesystem-safe cache file names.
fn key_hash(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn cache_file_name(key_text: &str) -> String {
    format!("live-{:016x}.{CACHE_EXTENSION}", key_hash(key_text))
}

fn parse_timeframe_code(code: &str) -> Option<Timeframe> {
    code.parse::<Timeframe>().ok()
}

/// Serializes one series' closed history (versioned tab-separated text header plus rows).
fn format_cache(key: &SeriesKey, bars: &[ClosedBar], saved_at_ms: i64) -> String {
    let mut text = String::with_capacity(128 + bars.len() * 68);
    text.push_str(&format!(
        "{CACHE_HEADER_TAG}\t{CACHE_FORMAT_VERSION}\t{}\t{}\t{}\t{}\t{}\t{saved_at_ms}\t{}\n",
        key.venue().to_ascii_uppercase(),
        key.market_type().id(),
        key.symbol(),
        key.expiry()
            .map_or_else(String::new, |expiry| expiry.to_string()),
        key.timeframe().code(),
        bars.len()
    ));
    for bar in bars {
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            bar.time(),
            bar.open(),
            bar.high(),
            bar.low(),
            bar.close(),
            bar.volume()
        ));
    }
    text
}

struct ParsedCache {
    /// Canonical v2 key text used by the in-memory map.
    key_text: String,
    /// Key text whose hash produced the on-disk file name (v1 legacy text for v1 files).
    file_key_text: String,
    /// True for the v2 header carrying market type and expiry.
    is_v2: bool,
    saved_at_ms: i64,
    bars: Vec<ClosedBar>,
}

fn parse_row(fields: &[&str], index: usize, timeframe: Timeframe) -> Result<ClosedBar, String> {
    let time = fields[0]
        .parse::<i64>()
        .map_err(|_| format!("bar {index}: time is not an integer"))?;
    let mut values = [0.0f64; 5];
    for (slot, raw) in values.iter_mut().zip(&fields[1..]) {
        *slot = raw
            .parse::<f64>()
            .map_err(|_| format!("bar {index}: value '{raw}' is not a number"))?;
    }
    let bar = ClosedBar::new(time, values[0], values[1], values[2], values[3], values[4])
        .map_err(|error| format!("bar {index}: {error}"))?;
    if !crate::trade_bars::uses_trade_feed(timeframe)
        && timeframe.bucket_start(bar.time()) != Some(bar.time())
    {
        return Err(format!(
            "bar {index}: time is not aligned to {}",
            timeframe.code()
        ));
    }
    Ok(bar)
}

/// Parses and strictly validates one cache file.
fn parse_cache(text: &str) -> Result<ParsedCache, String> {
    let mut lines = text.lines();
    let header = lines
        .next()
        .ok_or_else(|| String::from("cache file is empty"))?;
    let fields: Vec<&str> = header.split('\t').collect();
    if fields[0] != CACHE_HEADER_TAG {
        return Err(String::from("unrecognised cache header"));
    }
    let is_v2 = match fields.get(1).copied() {
        Some(CACHE_FORMAT_VERSION) => {
            if fields.len() != CACHE_HEADER_FIELDS {
                return Err(String::from("unrecognised cache header"));
            }
            true
        }
        Some(CACHE_V1_FORMAT_VERSION) => {
            if fields.len() != CACHE_V1_HEADER_FIELDS {
                return Err(String::from("unrecognised cache header"));
            }
            false
        }
        _ => return Err(String::from("unrecognised cache header")),
    };
    let (market_type, expiry, venue, symbol, timeframe_code, saved_at_field, count_field) = if is_v2
    {
        let market_type = MarketType::from_id(fields[3])
            .ok_or_else(|| format!("unknown market type '{}'", fields[3]))?;
        let expiry = match fields[5] {
            "" => None,
            raw => Some(
                Expiry::parse(raw)
                    .map_err(|error| format!("cache header expiry is invalid: {error}"))?,
            ),
        };
        (
            market_type,
            expiry,
            fields[2],
            fields[4],
            fields[6],
            fields[7],
            fields[8],
        )
    } else {
        (
            MarketType::Spot,
            None,
            fields[2],
            fields[3],
            fields[4],
            fields[5],
            fields[6],
        )
    };
    let timeframe = parse_timeframe_code(timeframe_code)
        .ok_or_else(|| format!("unknown timeframe code '{timeframe_code}'"))?;
    let saved_at_ms = saved_at_field
        .parse::<i64>()
        .map_err(|_| String::from("cache header timestamp is not an integer"))?;
    if saved_at_ms <= 0 {
        return Err(String::from("cache header timestamp must be positive"));
    }
    let count = count_field
        .parse::<usize>()
        .map_err(|_| String::from("cache header bar count is not an integer"))?;
    if count == 0 || count > MAX_CACHED_BARS {
        return Err(format!(
            "cache header bar count {count} is outside 1..={MAX_CACHED_BARS}"
        ));
    }
    let key = if market_type == MarketType::Spot && expiry.is_none() {
        SeriesKey::new(venue.to_owned(), symbol.to_owned(), timeframe)
    } else {
        SeriesKey::for_market(
            venue.to_owned(),
            market_type,
            symbol.to_owned(),
            expiry,
            timeframe,
        )
    }
    .map_err(|error| format!("cache header series key is invalid: {error}"))?;
    let file_key_text = if is_v2 {
        cache_key_text(&key)
    } else {
        legacy_cache_key_text(&key)
    };
    let mut bars: Vec<ClosedBar> = Vec::with_capacity(count);
    for (index, line) in lines.enumerate() {
        if bars.len() >= count {
            return Err(format!(
                "cache has more than the declared {count} bar lines"
            ));
        }
        if line.is_empty() {
            return Err(format!("bar {} is an empty line", index + 1));
        }
        let row: Vec<&str> = line.split('\t').collect();
        if row.len() != CACHE_ROW_FIELDS {
            return Err(format!(
                "bar {} has {} fields, expected {CACHE_ROW_FIELDS}",
                index + 1,
                row.len()
            ));
        }
        let bar = parse_row(&row, index + 1, timeframe)?;
        if let Some(previous) = bars.last()
            && bar.time() <= previous.time()
        {
            return Err(format!(
                "bar {} time {} is not after {}",
                index + 1,
                bar.time(),
                previous.time()
            ));
        }
        bars.push(bar);
    }
    if bars.len() != count {
        return Err(format!(
            "cache declares {count} bars but contains {}",
            bars.len()
        ));
    }
    Ok(ParsedCache {
        key_text: cache_key_text(&key),
        file_key_text,
        is_v2,
        saved_at_ms,
        bars,
    })
}

/// Removes hidden temp files left by interrupted atomic writes.
fn cleanup_stale_cache_temps(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with(TEMP_PREFIX)
            && name.contains(".cache.tmp.")
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn quarantine_cache(path: &Path, detail: &str, warnings: &mut Vec<String>) {
    let quarantine = path.with_extension("cache.corrupt");
    let _ = fs::remove_file(&quarantine);
    let quarantined = fs::rename(path, &quarantine).is_ok();
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    warnings.push(format!(
        "Live history cache {name} was corrupt and ignored ({detail}){}",
        if quarantined {
            "; moved to a .corrupt file"
        } else {
            ""
        }
    ));
}

/// Reads the header timestamp of a cache file for eviction ordering (bounded read).
fn read_header_saved_at(path: &Path) -> Option<i64> {
    let file = File::open(path).ok()?;
    let mut header = String::new();
    let mut reader = BufReader::new(file.take(512));
    reader.read_line(&mut header).ok()?;
    let fields: Vec<&str> = header.trim_end().split('\t').collect();
    if fields[0] != CACHE_HEADER_TAG
        || !matches!(
            fields.get(1).copied(),
            Some(CACHE_FORMAT_VERSION) | Some(CACHE_V1_FORMAT_VERSION)
        )
        || fields.len() != CACHE_HEADER_FIELDS && fields.len() != CACHE_V1_HEADER_FIELDS
    {
        return None;
    }
    fields[fields.len() - 2].parse::<i64>().ok()
}

struct CacheWrite {
    file_name: String,
    key: SeriesKey,
    saved_at_ms: i64,
    now_ms: i64,
    bars: Vec<ClosedBar>,
}

fn write_cache_file(dir: &Path, write: &CacheWrite) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|error| format!("create cache directory: {error}"))?;
    let text = format_cache(&write.key, &write.bars, write.saved_at_ms);
    let target = dir.join(&write.file_name);
    let temp = dir.join(format!(
        ".{}.tmp.{}.{}",
        write.file_name,
        std::process::id(),
        write.saved_at_ms
    ));
    let outcome = (|| -> std::io::Result<()> {
        let mut file = File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, &target)
    })();
    if let Err(error) = outcome {
        let _ = fs::remove_file(&temp);
        return Err(format!("write {}: {error}", target.display()));
    }
    Ok(())
}

/// Enforces TTL, entry-count and total-size bounds on the cache directory.
fn enforce_cache_bounds(dir: &Path, keep_file: &str, now_ms: i64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(String, PathBuf, i64, u64)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with('.') || !name.ends_with(&format!(".{CACHE_EXTENSION}")) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let saved_at = read_header_saved_at(&entry.path()).unwrap_or(0);
        files.push((name.to_owned(), entry.path(), saved_at, metadata.len()));
    }
    files.retain(|(name, path, saved_at, _)| {
        let expired = now_ms.saturating_sub(*saved_at) > HISTORY_CACHE_TTL_MS;
        if expired && name != keep_file {
            let _ = fs::remove_file(path);
            false
        } else {
            true
        }
    });
    files.sort_by(|left, right| left.2.cmp(&right.2).then_with(|| left.0.cmp(&right.0)));
    let mut count = files.len();
    let mut total_bytes: u64 = files.iter().map(|(_, _, _, size)| *size).sum();
    for (name, path, _, size) in &files {
        if count <= MAX_CACHE_ENTRIES && total_bytes <= MAX_CACHE_TOTAL_BYTES {
            break;
        }
        if name == keep_file {
            continue;
        }
        if fs::remove_file(path).is_ok() {
            count = count.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(*size);
        }
    }
}

fn cache_writer_loop(dir: PathBuf, receiver: Receiver<CacheWrite>) {
    for write in receiver {
        if write_cache_file(&dir, &write).is_ok() {
            enforce_cache_bounds(&dir, &write.file_name, write.now_ms);
        }
    }
}

struct CachedEntry {
    bars: Vec<ClosedBar>,
    saved_at_ms: i64,
}

/// In-memory + persistent closed-history cache owned by the app.
///
/// Reads are served from the bounded in-memory map on the UI thread; disk writes are batched on
/// a dedicated writer thread (see the module documentation for the storage policy).
pub struct HistoryCache {
    dir: PathBuf,
    entries: HashMap<String, CachedEntry>,
    disk_saves: HashMap<String, i64>,
    sender: Option<Sender<CacheWrite>>,
    worker: Option<JoinHandle<()>>,
}

impl HistoryCache {
    /// Loads valid cache files from `workspace_dir` and starts the cache writer thread.
    ///
    /// Missing cache directories are normal (no warning). Corrupt, oversized, misnamed or
    /// unreadable files are ignored/quarantined and reported in the returned warnings.
    pub fn load(workspace_dir: &Path) -> (Self, Vec<String>) {
        let dir = cache_dir(workspace_dir);
        cleanup_stale_cache_temps(&dir);
        let mut warnings = Vec::new();
        let mut entries: HashMap<String, CachedEntry> = HashMap::new();
        let mut sizes: HashMap<String, u64> = HashMap::new();
        let mut v2_keys: std::collections::HashSet<String> = std::collections::HashSet::new();
        if let Ok(read_dir) = fs::read_dir(&dir) {
            for entry in read_dir.flatten() {
                let name_os = entry.file_name();
                let Some(file_name) = name_os.to_str() else {
                    continue;
                };
                if file_name.starts_with('.')
                    || !file_name.ends_with(&format!(".{CACHE_EXTENSION}"))
                {
                    continue;
                }
                let path = entry.path();
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                if !metadata.is_file() {
                    continue;
                }
                if metadata.len() > MAX_CACHE_FILE_BYTES {
                    let detail = format!(
                        "cache file is {} bytes, above the {MAX_CACHE_FILE_BYTES} byte limit",
                        metadata.len()
                    );
                    quarantine_cache(&path, &detail, &mut warnings);
                    continue;
                }
                let bytes = match fs::read(&path) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        warnings.push(format!(
                            "Live history cache {file_name} could not be read and was ignored: {error}"
                        ));
                        continue;
                    }
                };
                let Ok(text) = String::from_utf8(bytes) else {
                    quarantine_cache(&path, "cache file is not valid UTF-8", &mut warnings);
                    continue;
                };
                match parse_cache(&text) {
                    Ok(parsed) => {
                        if cache_file_name(&parsed.file_key_text) != file_name {
                            quarantine_cache(
                                &path,
                                "cache file name does not match its series key",
                                &mut warnings,
                            );
                            continue;
                        }
                        // A v2 file supersedes a legacy v1 file for the same spot series;
                        // otherwise the newer saved timestamp wins.
                        let take = match entries.get(&parsed.key_text) {
                            None => true,
                            Some(existing) => {
                                let existing_v2 = v2_keys.contains(&parsed.key_text);
                                (parsed.is_v2, parsed.saved_at_ms)
                                    > (existing_v2, existing.saved_at_ms)
                            }
                        };
                        if take {
                            if parsed.is_v2 {
                                v2_keys.insert(parsed.key_text.clone());
                            }
                            sizes.insert(parsed.key_text.clone(), metadata.len());
                            entries.insert(
                                parsed.key_text,
                                CachedEntry {
                                    bars: parsed.bars,
                                    saved_at_ms: parsed.saved_at_ms,
                                },
                            );
                        }
                    }
                    Err(detail) => quarantine_cache(&path, &detail, &mut warnings),
                }
            }
        }
        // Keep the newest entries within the in-memory bounds; older files are evicted on the
        // next cache write by the writer thread.
        if entries.len() > MAX_CACHE_ENTRIES {
            let mut keys: Vec<(String, i64)> = entries
                .iter()
                .map(|(key, entry)| (key.clone(), entry.saved_at_ms))
                .collect();
            keys.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
            for (key, _) in keys.into_iter().skip(MAX_CACHE_ENTRIES) {
                entries.remove(&key);
                sizes.remove(&key);
            }
        }
        let mut total_bytes: u64 = sizes.values().sum();
        if total_bytes > MAX_CACHE_TOTAL_BYTES {
            let mut keys: Vec<(String, i64)> = entries
                .iter()
                .map(|(key, entry)| (key.clone(), entry.saved_at_ms))
                .collect();
            keys.sort_by(|left, right| left.1.cmp(&right.1).then_with(|| left.0.cmp(&right.0)));
            for (key, _) in keys {
                if total_bytes <= MAX_CACHE_TOTAL_BYTES {
                    break;
                }
                if let Some(size) = sizes.remove(&key) {
                    total_bytes = total_bytes.saturating_sub(size);
                }
                entries.remove(&key);
            }
        }
        let (sender, receiver) = mpsc::channel::<CacheWrite>();
        let dir_for_thread = dir.clone();
        let worker = thread::Builder::new()
            .name(String::from("ochart-live-cache"))
            .spawn(move || cache_writer_loop(dir_for_thread, receiver))
            .ok();
        let sender = if worker.is_some() { Some(sender) } else { None };
        (
            Self {
                dir,
                entries,
                disk_saves: HashMap::new(),
                sender,
                worker,
            },
            warnings,
        )
    }

    /// Cache directory backing this instance.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Number of series currently held in memory.
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// Returns cached closed bars for `key` when the entry is younger than the TTL.
    ///
    /// Expired entries are dropped from memory and reported as a miss. A `now_ms` of 0 (the
    /// app clock before its first tick while a restored live pane requests at open) treats
    /// entries as fresh previews; the first tick publishes the real clock.
    pub fn get(&mut self, key: &SeriesKey, now_ms: i64) -> Option<Vec<ClosedBar>> {
        let key_text = cache_key_text(key);
        let entry = self.entries.get(&key_text)?;
        if now_ms.saturating_sub(entry.saved_at_ms) > HISTORY_CACHE_TTL_MS {
            self.entries.remove(&key_text);
            return None;
        }
        Some(entry.bars.clone())
    }

    /// Stores closed bars for `key` in memory and schedules an atomic disk write.
    ///
    /// `force_disk` writes on every call (fresh history, older pages, gap heals); otherwise the
    /// write is throttled to one per [`CACHE_SAVE_MIN_INTERVAL_MS`] per series while the
    /// in-memory entry is always updated. Only the newest [`MAX_CACHED_BARS`] bars are kept.
    ///
    /// A non-positive `now_ms` (the app clock before its first tick while a restored live pane
    /// refreshes during `App::open`) is ignored: the saved timestamp must be positive or the
    /// strict loader would quarantine the file as corrupt on the next launch. The next store
    /// after the first tick persists the history normally.
    pub fn store(&mut self, key: &SeriesKey, bars: &[ClosedBar], now_ms: i64, force_disk: bool) {
        if bars.is_empty() || now_ms <= 0 {
            return;
        }
        let key_text = cache_key_text(key);
        let capped = if bars.len() > MAX_CACHED_BARS {
            &bars[bars.len() - MAX_CACHED_BARS..]
        } else {
            bars
        };
        self.entries.insert(
            key_text.clone(),
            CachedEntry {
                bars: capped.to_vec(),
                saved_at_ms: now_ms,
            },
        );
        while self.entries.len() > MAX_CACHE_ENTRIES {
            let oldest = self
                .entries
                .iter()
                .filter(|(candidate, _)| *candidate != &key_text)
                .min_by(|left, right| {
                    left.1
                        .saved_at_ms
                        .cmp(&right.1.saved_at_ms)
                        .then_with(|| left.0.cmp(right.0))
                })
                .map(|(candidate, _)| candidate.clone());
            let Some(oldest) = oldest else {
                break;
            };
            self.entries.remove(&oldest);
        }
        if !force_disk
            && let Some(last) = self.disk_saves.get(&key_text)
            && now_ms.saturating_sub(*last) < CACHE_SAVE_MIN_INTERVAL_MS
        {
            return;
        }
        let Some(sender) = &self.sender else {
            return;
        };
        let write = CacheWrite {
            file_name: cache_file_name(&key_text),
            key: key.clone(),
            saved_at_ms: now_ms,
            now_ms,
            bars: capped.to_vec(),
        };
        if sender.send(write).is_ok() {
            self.disk_saves.insert(key_text, now_ms);
        }
    }

    /// Drops the writer channel and joins the writer thread, flushing pending writes.
    pub fn flush_and_join(&mut self) {
        self.sender = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for HistoryCache {
    fn drop(&mut self) {
        self.flush_and_join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    const T0: i64 = 1_767_225_600_000;
    const MINUTE: i64 = 60_000;

    fn temp_dir(label: &str) -> PathBuf {
        let index = COUNTER.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir()
            .join("ochart-history-cache-tests")
            .join(format!("{label}-{}-{index}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("create test dir");
        dir
    }

    fn key(symbol: &str) -> SeriesKey {
        SeriesKey::new("BINANCE", symbol, Timeframe::M1).expect("series key")
    }

    fn bars(start: i64, count: usize) -> Vec<ClosedBar> {
        (0..count)
            .map(|index| {
                let close = 100.0 + index as f64;
                ClosedBar::new(
                    start + index as i64 * MINUTE,
                    close,
                    close + 1.5,
                    close - 1.0,
                    close + 0.5,
                    10.0 + index as f64,
                )
                .expect("bar")
            })
            .collect()
    }

    fn wait_for_file(path: &Path) -> String {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(text) = fs::read_to_string(path) {
                return text;
            }
            assert!(
                Instant::now() < deadline,
                "cache file never appeared: {path:?}"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn cache_files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|entry| entry.file_name().into_string().ok())
                    .filter(|name| name.ends_with(".cache"))
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn store_get_and_reload_from_disk_roundtrip() {
        let dir = temp_dir("roundtrip");
        let (mut cache, warnings) = HistoryCache::load(&dir);
        assert!(warnings.is_empty());
        let series = key("BTCUSDT");
        let data = bars(T0, 4);
        cache.store(&series, &data, 10_000, true);
        assert_eq!(cache.get(&series, 10_000).as_deref(), Some(data.as_slice()));
        cache.flush_and_join();
        drop(cache);

        let (mut reloaded, warnings) = HistoryCache::load(&dir);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(reloaded.entry_count(), 1);
        assert_eq!(
            reloaded.get(&series, 12_000).as_deref(),
            Some(data.as_slice())
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn nonpositive_clock_store_is_skipped_and_never_writes_unloadable_cache() {
        let dir = temp_dir("zero-clock");
        let (mut cache, warnings) = HistoryCache::load(&dir);
        assert!(warnings.is_empty());
        let series = key("BTCUSDT");
        let data = bars(T0, 3);
        // App::open requests a restored live pane before the first tick publishes now_ms = 0.
        cache.store(&series, &data, 0, true);
        cache.store(&series, &data, -5, true);
        assert_eq!(
            cache.entry_count(),
            0,
            "non-positive clock store is skipped"
        );
        cache.flush_and_join();
        assert!(
            cache_files(&cache_dir(&dir)).is_empty(),
            "no cache file is written before the clock is known"
        );
        drop(cache);

        // The next launch finds no file to quarantine and reports no false recovery warning.
        let (mut reopened, warnings) = HistoryCache::load(&dir);
        assert!(warnings.is_empty(), "no quarantine warning: {warnings:?}");
        assert_eq!(reopened.entry_count(), 0);
        let leftovers: Vec<String> = fs::read_dir(cache_dir(&dir))
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|entry| entry.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            leftovers.is_empty(),
            "no cache or quarantine files: {leftovers:?}"
        );

        // Once the first tick publishes the clock the same history caches normally.
        reopened.store(&series, &data, 10_000, true);
        assert_eq!(
            reopened.get(&series, 10_000).as_deref(),
            Some(data.as_slice())
        );
        reopened.flush_and_join();
        drop(reopened);
        let (mut reloaded, warnings) = HistoryCache::load(&dir);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            reloaded.get(&series, 12_000).as_deref(),
            Some(data.as_slice())
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ttl_expiry_ignores_and_drops_expired_entries() {
        let dir = temp_dir("ttl");
        let (mut cache, _) = HistoryCache::load(&dir);
        let series = key("ETHUSDT");
        let data = bars(T0, 2);
        cache.store(&series, &data, 10_000, false);
        assert!(cache.get(&series, 10_000 + HISTORY_CACHE_TTL_MS).is_some());
        assert!(
            cache
                .get(&series, 10_000 + HISTORY_CACHE_TTL_MS + 1)
                .is_none()
        );
        assert_eq!(cache.entry_count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn throttled_store_updates_memory_without_rewriting_disk() {
        let dir = temp_dir("throttle");
        let (mut cache, _) = HistoryCache::load(&dir);
        let series = key("BTCUSDT");
        let initial = bars(T0, 2);
        cache.store(&series, &initial, 10_000, true);
        let file = cache_dir(&dir).join(cache_file_name(&cache_key_text(&series)));
        let first = wait_for_file(&file);
        assert_eq!(parse_cache(&first).expect("parse first").bars, initial);

        // Inside the 2 s throttle window: memory updates, disk is left alone.
        let second = bars(T0, 3);
        cache.store(&series, &second, 10_500, false);
        assert_eq!(
            cache.get(&series, 10_500).as_deref(),
            Some(second.as_slice())
        );
        thread::sleep(Duration::from_millis(120));
        assert_eq!(fs::read_to_string(&file).expect("read"), first);

        // Past the window: the next throttled store writes the newest bars.
        let third = bars(T0, 4);
        cache.store(&series, &third, 12_001, false);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let text = fs::read_to_string(&file).expect("read");
            if parse_cache(&text).expect("parse latest").bars == third {
                break;
            }
            assert!(Instant::now() < deadline, "throttled write did not land");
            thread::sleep(Duration::from_millis(2));
        }
        cache.flush_and_join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_truncates_to_newest_bars() {
        let dir = temp_dir("truncate");
        let (mut cache, _) = HistoryCache::load(&dir);
        let series = key("SOLUSDT");
        let data = bars(T0, MAX_CACHED_BARS + 5);
        cache.store(&series, &data, 10_000, false);
        let stored = cache.get(&series, 10_000).expect("cached");
        assert_eq!(stored.len(), MAX_CACHED_BARS);
        assert_eq!(stored[0], data[5]);
        assert_eq!(stored[MAX_CACHED_BARS - 1], data[MAX_CACHED_BARS + 4]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_oversized_and_misnamed_files_are_quarantined_with_warnings() {
        let dir = temp_dir("corrupt");
        let cache_root = cache_dir(&dir);
        fs::create_dir_all(&cache_root).expect("cache dir");
        fs::write(
            cache_root.join("live-0000000000000000.cache"),
            "not a cache",
        )
        .expect("write");
        fs::write(
            cache_root.join("live-1111111111111111.cache"),
            vec![b'x'; MAX_CACHE_FILE_BYTES as usize + 1],
        )
        .expect("write oversized");
        let series = key("BTCUSDT");
        let valid = format_cache(&series, &bars(T0, 2), 10_000);
        fs::write(cache_root.join("live-deadbeefdeadbeef.cache"), valid).expect("write misnamed");
        fs::write(
            cache_root.join("live-2222222222222222.cache"),
            [0xff, 0xfe, 0xfd],
        )
        .expect("write utf8");

        let (mut cache, warnings) = HistoryCache::load(&dir);
        assert_eq!(cache.entry_count(), 0);
        assert_eq!(warnings.len(), 4, "{warnings:?}");
        assert!(
            warnings
                .iter()
                .all(|warning| warning.contains("was corrupt and ignored"))
        );
        assert!(
            cache_root
                .join("live-0000000000000000.cache.corrupt")
                .exists()
        );
        assert!(
            cache_root
                .join("live-1111111111111111.cache.corrupt")
                .exists()
        );
        assert!(
            cache_root
                .join("live-deadbeefdeadbeef.cache.corrupt")
                .exists()
        );
        assert!(
            cache_root
                .join("live-2222222222222222.cache.corrupt")
                .exists()
        );
        assert!(cache.get(&series, 10_000).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_cache_rejects_malformed_content() {
        let series = key("BTCUSDT");
        let data = bars(T0, 3);
        let valid = format_cache(&series, &data, 10_000);
        let parsed = parse_cache(&valid).expect("valid cache");
        assert_eq!(parsed.bars, data);
        assert_eq!(parsed.saved_at_ms, 10_000);
        assert_eq!(parsed.key_text, "BINANCE|spot|BTCUSDT||1m");
        assert_eq!(parsed.file_key_text, parsed.key_text);

        let mut lines: Vec<String> = valid.lines().map(str::to_owned).collect();
        // Wrong declared count.
        lines[0] = lines[0].replace("\t3", "\t4");
        assert!(parse_cache(&lines.join("\n")).is_err());
        // Extra row beyond the declared count.
        let mut extra = valid.clone();
        extra.push_str(valid.lines().nth(3).expect("row"));
        extra.push('\n');
        assert!(parse_cache(&extra).is_err());
        // Non-ascending times.
        let mut rows: Vec<String> = valid.lines().skip(1).take(2).map(str::to_owned).collect();
        rows.reverse();
        let swapped = format!("{}\n{}\n", lines[0], rows.join("\n"));
        assert!(parse_cache(&swapped).is_err());
        // Unknown timeframe / tag.
        assert!(parse_cache(&valid.replace("\t1m\t", "\t7x\t")).is_err());
        assert!(parse_cache(&valid.replace(CACHE_HEADER_TAG, "other")).is_err());
        // Non-positive timestamp.
        assert!(parse_cache(&valid.replace("\t10000\t", "\t0\t")).is_err());
        // Unaligned bar time and invalid OHLCV.
        let misaligned = format_cache(&series, &bars(T0 + 1, 3), 10_000);
        assert!(parse_cache(&misaligned).is_err());
        let mut fields: Vec<&str> = valid.lines().nth(1).expect("row").split('\t').collect();
        fields[3] = "999";
        let mut bad_rows: Vec<String> = valid.lines().map(str::to_owned).collect();
        bad_rows[1] = fields.join("\t");
        assert!(parse_cache(&bad_rows.join("\n")).is_err());
        assert!(parse_cache("").is_err());
    }

    #[test]
    fn stale_temp_files_are_cleaned_and_unrelated_files_kept() {
        let dir = temp_dir("temps");
        let cache_root = cache_dir(&dir);
        fs::create_dir_all(&cache_root).expect("cache dir");
        let temp = cache_root.join(".live-abc.cache.tmp.999.1234");
        fs::write(&temp, "partial").expect("write temp");
        let notes = cache_root.join("notes.txt");
        fs::write(&notes, "keep").expect("write notes");
        let (cache, warnings) = HistoryCache::load(&dir);
        assert!(warnings.is_empty());
        assert!(!temp.exists(), "stale temp file removed on load");
        assert!(notes.exists(), "unrelated file kept");
        assert_eq!(cache.entry_count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_eviction_bounds_entry_count_and_keeps_newest() {
        let dir = temp_dir("evict");
        let (mut cache, _) = HistoryCache::load(&dir);
        let data = bars(T0, 2);
        for index in 0..MAX_CACHE_ENTRIES + 3 {
            let series = SeriesKey::new("BINANCE", format!("SYM{index:03}USDT"), Timeframe::M1)
                .expect("key");
            cache.store(&series, &data, 10_000 + index as i64, true);
        }
        cache.flush_and_join();
        let files = cache_files(&cache_dir(&dir));
        assert_eq!(files.len(), MAX_CACHE_ENTRIES, "{files:?}");
        let newest = SeriesKey::new(
            "BINANCE",
            format!("SYM{:03}USDT", MAX_CACHE_ENTRIES + 2),
            Timeframe::M1,
        )
        .expect("key");
        assert!(
            cache_dir(&dir)
                .join(cache_file_name(&cache_key_text(&newest)))
                .exists()
        );
        let oldest = SeriesKey::new("BINANCE", "SYM000USDT", Timeframe::M1).expect("key");
        assert!(
            !cache_dir(&dir)
                .join(cache_file_name(&cache_key_text(&oldest)))
                .exists()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_keeps_only_newest_entries_within_bounds() {
        let dir = temp_dir("load-bound");
        let cache_root = cache_dir(&dir);
        fs::create_dir_all(&cache_root).expect("cache dir");
        let data = bars(T0, 2);
        for index in 0..MAX_CACHE_ENTRIES + 2 {
            let series = SeriesKey::new("BINANCE", format!("SYM{index:03}USDT"), Timeframe::M1)
                .expect("key");
            let text = format_cache(&series, &data, 10_000 + index as i64);
            fs::write(
                cache_root.join(cache_file_name(&cache_key_text(&series))),
                text,
            )
            .expect("write");
        }
        let (mut cache, warnings) = HistoryCache::load(&dir);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(cache.entry_count(), MAX_CACHE_ENTRIES);
        let newest = SeriesKey::new(
            "BINANCE",
            format!("SYM{:03}USDT", MAX_CACHE_ENTRIES + 1),
            Timeframe::M1,
        )
        .expect("key");
        let oldest = SeriesKey::new("BINANCE", "SYM000USDT", Timeframe::M1).expect("key");
        assert!(cache.get(&newest, 20_000).is_some());
        assert!(cache.get(&oldest, 20_000).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn writer_enforces_ttl_when_saving_other_series() {
        let dir = temp_dir("writer-ttl");
        let (mut cache, _) = HistoryCache::load(&dir);
        let old = key("OLDUSDT");
        let fresh = key("NEWUSDT");
        let data = bars(T0, 2);
        cache.store(&old, &data, 10_000, true);
        cache.flush_and_join();
        drop(cache);
        let (mut cache, _) = HistoryCache::load(&dir);
        let expired_at = 10_000 + HISTORY_CACHE_TTL_MS + 1;
        cache.store(&fresh, &data, expired_at, true);
        cache.flush_and_join();
        let cache_root = cache_dir(&dir);
        assert!(
            cache_root
                .join(cache_file_name(&cache_key_text(&fresh)))
                .exists()
        );
        assert!(
            !cache_root
                .join(cache_file_name(&cache_key_text(&old)))
                .exists()
        );
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn tick_timeframe_cache_roundtrips_without_bucket_alignment() {
        let dir = temp_dir("tick-roundtrip");
        let (mut cache, warnings) = HistoryCache::load(&dir);
        assert!(warnings.is_empty());
        let series = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::Ticks(10)).expect("tick key");
        let tick_bars = vec![
            ClosedBar::new(T0 + 15_000, 100.0, 101.0, 99.0, 100.5, 10.0).expect("bar"),
            ClosedBar::new(T0 + 25_003, 100.5, 102.0, 100.0, 101.5, 12.0).expect("bar"),
            ClosedBar::new(T0 + 25_004, 101.5, 101.5, 100.0, 100.2, 3.0).expect("bar"),
        ];
        cache.store(&series, &tick_bars, 10_000, true);
        assert_eq!(
            cache.get(&series, 10_000).as_deref(),
            Some(tick_bars.as_slice())
        );
        cache.flush_and_join();
        drop(cache);
        let (mut reloaded, warnings) = HistoryCache::load(&dir);
        assert!(warnings.is_empty(), "{warnings:?}");
        let loaded = reloaded.get(&series, 10_000).expect("cached tick bars");
        assert_eq!(loaded.as_slice(), tick_bars.as_slice());
        // Tick cache entries never collide with the same symbol's time-frame cache.
        assert!(reloaded.get(&key("BTCUSDT"), 10_000).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    fn perp(symbol: &str) -> SeriesKey {
        SeriesKey::for_market(
            "BINANCE",
            MarketType::Perpetual,
            symbol,
            None,
            Timeframe::M1,
        )
        .expect("perp series key")
    }

    fn future(symbol: &str, expiry: &str) -> SeriesKey {
        SeriesKey::for_market(
            "DERIBIT",
            MarketType::Future,
            symbol,
            Some(Expiry::parse(expiry).expect("expiry")),
            Timeframe::M1,
        )
        .expect("future series key")
    }

    /// Builds a v1 (spot-only) cache file exactly as pre-multi-market builds wrote it.
    fn legacy_v1_cache(key: &SeriesKey, bars: &[ClosedBar], saved_at_ms: i64) -> String {
        let mut text = format!(
            "ochart-live-history-cache\tv1\t{}\t{}\t{}\t{saved_at_ms}\t{}\n",
            key.venue().to_ascii_uppercase(),
            key.symbol(),
            key.timeframe().code(),
            bars.len()
        );
        for bar in bars {
            text.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\n",
                bar.time(),
                bar.open(),
                bar.high(),
                bar.low(),
                bar.close(),
                bar.volume()
            ));
        }
        text
    }

    #[test]
    fn legacy_v1_cache_loads_as_spot_and_never_leaks_to_perp() {
        let dir = temp_dir("v1-migration");
        let cache_root = cache_dir(&dir);
        fs::create_dir_all(&cache_root).expect("cache dir");
        let spot = key("BTCUSDT");
        let perpetual = perp("BTCUSDT");
        let spot_bars = bars(T0, 3);
        let legacy_text = legacy_v1_cache(&spot, &spot_bars, 10_000);
        fs::write(
            cache_root.join(cache_file_name(&legacy_cache_key_text(&spot))),
            legacy_text,
        )
        .expect("write legacy v1 file");

        let (mut cache, warnings) = HistoryCache::load(&dir);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(cache.entry_count(), 1);
        assert_eq!(
            cache.get(&spot, 10_000).as_deref(),
            Some(spot_bars.as_slice())
        );
        assert!(
            cache.get(&perpetual, 10_000).is_none(),
            "spot cache must not leak to perp"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn spot_perp_and_dated_futures_never_share_cache_files_or_entries() {
        let dir = temp_dir("market-separation");
        let (mut cache, warnings) = HistoryCache::load(&dir);
        assert!(warnings.is_empty());
        let spot = key("BTCUSDT");
        let perpetual = perp("BTCUSDT");
        let march = future("BTC-27MAR26", "2026-03-27");
        let june = future("BTC-27MAR26", "2026-06-26");
        let spot_bars = bars(T0, 2);
        let perp_bars = bars(T0 + 10 * MINUTE, 3);
        let march_bars = bars(T0 + 20 * MINUTE, 4);
        let june_bars = bars(T0 + 30 * MINUTE, 5);
        for (series, data) in [
            (&spot, &spot_bars),
            (&perpetual, &perp_bars),
            (&march, &march_bars),
            (&june, &june_bars),
        ] {
            cache.store(series, data, 10_000, true);
        }
        assert_eq!(cache.entry_count(), 4);
        assert_eq!(
            cache.get(&spot, 10_000).as_deref(),
            Some(spot_bars.as_slice())
        );
        assert_eq!(
            cache.get(&perpetual, 10_000).as_deref(),
            Some(perp_bars.as_slice())
        );
        assert_eq!(
            cache.get(&march, 10_000).as_deref(),
            Some(march_bars.as_slice())
        );
        assert_eq!(
            cache.get(&june, 10_000).as_deref(),
            Some(june_bars.as_slice())
        );
        cache.flush_and_join();
        let first_line =
            fs::read_to_string(cache_dir(&dir).join(cache_file_name(&cache_key_text(&perpetual))))
                .expect("perp cache file")
                .lines()
                .next()
                .expect("header")
                .to_owned();
        assert!(
            first_line.contains("\tv2\tBINANCE\tperp\tBTCUSDT\t\t1m\t"),
            "{first_line}"
        );
        cache.flush_and_join();
        drop(cache);

        let (mut reloaded, warnings) = HistoryCache::load(&dir);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(reloaded.entry_count(), 4);
        assert_eq!(
            reloaded.get(&perpetual, 10_000).as_deref(),
            Some(perp_bars.as_slice())
        );
        assert_eq!(
            reloaded.get(&spot, 10_000).as_deref(),
            Some(spot_bars.as_slice())
        );
        assert_eq!(
            reloaded.get(&march, 10_000).as_deref(),
            Some(march_bars.as_slice())
        );
        assert_eq!(
            reloaded.get(&june, 10_000).as_deref(),
            Some(june_bars.as_slice())
        );
        assert_eq!(cache_files(&cache_dir(&dir)).len(), 4);
        let _ = fs::remove_dir_all(&dir);
    }
}
