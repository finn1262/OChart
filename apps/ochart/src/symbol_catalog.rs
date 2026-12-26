//! Per-venue symbol catalog: background instrument-list discovery, persistent cache with TTL
//! (stale-while-revalidate), ranked search and capped picker results.
//!
//! The UI thread never performs network or file IO for discovery: worker threads spawned by
//! [`SymbolCatalogManager`] call `VenueAdapter::fetch_symbols` through ochart-net, write the
//! per-venue cache file atomically (temp + `sync_all` + rename) and report back over an mpsc
//! channel drained by `App::pump_symbol_catalog`. Cache files live in the workspace directory
//! as `symbols-<venue>.cache` (plain text, no secrets). They are validated line by line on
//! load; corrupt files are ignored with a visible warning and quarantined as `.corrupt`.
//! Hidden `.symbols-<venue>.cache.tmp.*` files left by an interrupted write are removed on
//! startup and before the next save for that venue.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use ochart_adapters::CanonicalSymbol;
use ochart_net::{CancelToken, HttpClient};

use crate::live_feed::AdapterProvider;
use crate::probe::{WorkHook, WorkKind};
use crate::state::VenueInfo;

/// Maximum age of a live or cached symbol catalog before a background refresh is requested.
pub const SYMBOL_CATALOG_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// Maximum number of symbol matches offered by search and the top-bar dropdown.
///
/// 30 keeps the symbol list plus the status/retry row (31 rows of 28 DIP) inside the 900 DIP
/// reference window so the totals and error/retry state are visible without scrolling.
pub const SYMBOL_RESULT_LIMIT: usize = 30;
/// Maximum symbols accepted from one cache file.
const MAX_CACHED_SYMBOLS: usize = 20_000;
/// Maximum accepted cache file size before parsing (bytes); a full 20,000-symbol list is
/// about 2 MiB, so anything larger is treated as corrupt rather than read into memory.
const MAX_CACHE_FILE_BYTES: u64 = 4 * 1024 * 1024;
const CACHE_HEADER_TAG: &str = "ochart-symbol-cache";
const CACHE_FORMAT_VERSION: &str = "v1";
const CACHE_FIELD_COUNT: usize = 5;

/// Where the symbol list currently held for a venue came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogSource {
    /// Offline fallback list from the adapter's `default_symbols`.
    Default,
    /// Persistent cache written by an earlier successful discovery.
    Cache,
    /// Fresh list fetched from the venue during this run.
    Live,
}

impl CatalogSource {
    /// Short label used by status text.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Cache => "cached",
            Self::Live => "live",
        }
    }
}

/// Discovery status for one venue catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogStatus {
    /// No refresh has been requested yet; the default symbols are held.
    Idle,
    /// A background refresh is in flight; any previously held symbols stay searchable.
    Loading,
    /// The held symbols are current (fresh cache or completed live fetch).
    Ready,
    /// The last refresh failed. Previously held symbols (cached/default) stay searchable and
    /// the message is shown in the symbol picker status row and tooltip with a retry action.
    Failed(String),
}

/// One venue's symbol catalog snapshot held on the UI thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VenueCatalog {
    venue: String,
    symbols: Vec<CanonicalSymbol>,
    source: CatalogSource,
    status: CatalogStatus,
    fetched_at_ms: Option<i64>,
    warning: Option<String>,
}

impl VenueCatalog {
    fn new(venue: &str, symbols: Vec<CanonicalSymbol>) -> Self {
        Self {
            venue: venue.to_owned(),
            symbols,
            source: CatalogSource::Default,
            status: CatalogStatus::Idle,
            fetched_at_ms: None,
            warning: None,
        }
    }

    /// Venue code (for example `BINANCE`).
    pub fn venue(&self) -> &str {
        &self.venue
    }

    /// Symbols currently held (sorted by canonical symbol, deduplicated).
    pub fn symbols(&self) -> &[CanonicalSymbol] {
        &self.symbols
    }

    /// Number of symbols currently held.
    pub fn symbol_count(&self) -> usize {
        self.symbols.len()
    }

    /// Source of the currently held symbols.
    pub fn source(&self) -> CatalogSource {
        self.source
    }

    /// Discovery status.
    pub fn status(&self) -> &CatalogStatus {
        &self.status
    }

    /// Whether the held symbols include `symbol` (exact canonical match).
    pub fn contains(&self, symbol: &str) -> bool {
        self.symbols
            .iter()
            .any(|candidate| candidate.symbol() == symbol)
    }

    /// Time the held list was fetched (app clock, UTC epoch ms), when known.
    pub fn fetched_at_ms(&self) -> Option<i64> {
        self.fetched_at_ms
    }

    /// Non-fatal warning (for example a failed cache write after a successful fetch).
    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    /// True when the held list is missing or older than [`SYMBOL_CATALOG_TTL_MS`].
    pub fn needs_refresh(&self, now_ms: i64) -> bool {
        match (self.source, self.fetched_at_ms) {
            (CatalogSource::Default, _) => true,
            (_, None) => true,
            (_, Some(fetched_at_ms)) => {
                now_ms.saturating_sub(fetched_at_ms) > SYMBOL_CATALOG_TTL_MS
            }
        }
    }

    /// True when a refresh is needed and no failed attempt is awaiting an explicit retry.
    pub fn wants_auto_refresh(&self, now_ms: i64) -> bool {
        match self.status {
            CatalogStatus::Idle => true,
            CatalogStatus::Loading | CatalogStatus::Failed(_) => false,
            CatalogStatus::Ready => self.needs_refresh(now_ms),
        }
    }
}

/// Ranked search result for one venue and query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolMatches {
    /// Matches in rank order (exact, then prefix, then contains), capped to the limit.
    pub symbols: Vec<CanonicalSymbol>,
    /// Number of matching symbols before the cap.
    pub total_matches: usize,
    /// Number of symbols in the venue catalog.
    pub total_symbols: usize,
}

/// Result of one background instrument-list refresh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogFetchOutcome {
    /// Discovered symbols (sorted, deduplicated, round-trip verified).
    pub symbols: Vec<CanonicalSymbol>,
    /// Cache write warning; the live list is still usable when set.
    pub cache_warning: Option<String>,
}

/// Message sent from a symbol-catalog worker thread to the UI thread.
#[derive(Debug)]
pub enum SymbolCatalogMessage {
    /// One refresh finished.
    Fetched {
        /// Venue code.
        venue: String,
        /// Request generation used to drop stale results.
        generation: u64,
        /// App-clock timestamp attached to the fetch (also written into the cache header).
        fetched_at_ms: i64,
        /// Discovered symbols plus optional cache warning, or a failure message.
        result: Result<CatalogFetchOutcome, String>,
    },
}

/// Cached symbols loaded from disk for one venue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedCatalog {
    /// Venue code.
    pub venue: String,
    /// Validated symbols.
    pub symbols: Vec<CanonicalSymbol>,
    /// Fetch time recorded in the cache header.
    pub fetched_at_ms: i64,
}

/// Result of loading every venue cache from the workspace directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadedCatalogs {
    /// Valid caches in venue-catalog order.
    pub entries: Vec<LoadedCatalog>,
    /// Visible warnings for corrupt or unreadable cache files.
    pub warnings: Vec<String>,
}

/// UI-thread store of per-venue catalogs plus ranked search and status text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SymbolCatalogStore {
    venues: BTreeMap<String, VenueCatalog>,
}

impl SymbolCatalogStore {
    /// Builds default catalogs from the static venue metadata (symbol names only).
    pub fn from_venue_info(venue_catalog: &[VenueInfo]) -> Self {
        let mut store = Self::default();
        for info in venue_catalog {
            let symbols = info
                .symbols
                .iter()
                .filter_map(|name| {
                    CanonicalSymbol::new(&info.code, name, name, name, name, "").ok()
                })
                .collect::<Vec<_>>();
            store.venues.insert(
                info.code.clone(),
                VenueCatalog::new(&info.code, dedup_preserving_order(symbols)),
            );
        }
        store
    }

    /// Builds default catalogs from the adapter provider's `default_symbols` lists.
    pub fn from_provider(provider: &dyn AdapterProvider, venue_catalog: &[VenueInfo]) -> Self {
        let mut store = Self::from_venue_info(venue_catalog);
        for info in venue_catalog {
            if let Some(adapter) = provider.adapter(&info.code) {
                let defaults = adapter.default_symbols();
                if !defaults.is_empty() {
                    store.venues.insert(
                        info.code.clone(),
                        VenueCatalog::new(&info.code, dedup_preserving_order(defaults)),
                    );
                }
            }
        }
        store
    }

    fn key(venue: &str) -> String {
        venue.trim().to_ascii_uppercase()
    }

    /// Catalog for `venue`, when known.
    pub fn get(&self, venue: &str) -> Option<&VenueCatalog> {
        self.venues.get(&Self::key(venue))
    }

    /// True when the venue has a catalog entry (excludes DEMO/dataset).
    pub fn contains_venue(&self, venue: &str) -> bool {
        self.venues.contains_key(&Self::key(venue))
    }

    /// Applies a validated cache loaded from disk.
    pub fn apply_cache(&mut self, venue: &str, symbols: Vec<CanonicalSymbol>, fetched_at_ms: i64) {
        let key = Self::key(venue);
        if let Some(entry) = self.venues.get_mut(&key)
            && !symbols.is_empty()
        {
            entry.symbols = sorted(symbols);
            entry.source = CatalogSource::Cache;
            entry.status = CatalogStatus::Ready;
            entry.fetched_at_ms = Some(fetched_at_ms);
            entry.warning = None;
        }
    }

    /// Marks a background refresh as in flight for `venue`, keeping held symbols searchable.
    pub fn begin_refresh(&mut self, venue: &str) {
        if let Some(entry) = self.venues.get_mut(&Self::key(venue)) {
            entry.status = CatalogStatus::Loading;
        }
    }

    /// Applies a successful background refresh.
    pub fn apply_fetched(
        &mut self,
        venue: &str,
        symbols: Vec<CanonicalSymbol>,
        fetched_at_ms: i64,
        warning: Option<String>,
    ) {
        if let Some(entry) = self.venues.get_mut(&Self::key(venue))
            && !symbols.is_empty()
        {
            entry.symbols = sorted(symbols);
            entry.source = CatalogSource::Live;
            entry.status = CatalogStatus::Ready;
            entry.fetched_at_ms = Some(fetched_at_ms);
            entry.warning = warning;
        }
    }

    /// Applies a failed background refresh, keeping the previously held symbols.
    pub fn apply_failed(&mut self, venue: &str, message: String) {
        if let Some(entry) = self.venues.get_mut(&Self::key(venue)) {
            entry.status = CatalogStatus::Failed(message);
        }
    }

    /// Ranked, capped matches for `venue` and `query`.
    pub fn matches(&self, venue: &str, query: &str, limit: usize) -> SymbolMatches {
        match self.get(venue) {
            Some(entry) => rank_symbol_matches(&entry.symbols, query, limit),
            None => SymbolMatches {
                symbols: Vec::new(),
                total_matches: 0,
                total_symbols: 0,
            },
        }
    }

    /// True when the held symbols include `symbol` for `venue`.
    pub fn contains_symbol(&self, venue: &str, symbol: &str) -> bool {
        self.get(venue).is_some_and(|entry| entry.contains(symbol))
    }

    /// One-line status summary for the picker tooltip and status row.
    pub fn status_text(&self, venue: &str) -> String {
        let Some(entry) = self.get(venue) else {
            return format!("{venue}: no symbol catalog");
        };
        let count = entry.symbol_count();
        let source = entry.source.label();
        let mut text = match &entry.status {
            CatalogStatus::Idle => format!("{count} {source} symbols (not refreshed yet)"),
            CatalogStatus::Loading => format!("{count} {source} symbols, refreshing..."),
            CatalogStatus::Ready => format!("{count} {source} symbols"),
            CatalogStatus::Failed(message) => {
                format!("{count} {source} symbols - refresh failed: {message}")
            }
        };
        if let Some(warning) = &entry.warning {
            text.push_str(" (");
            text.push_str(warning);
            text.push(')');
        }
        text
    }

    /// True when the venue catalog is in the failed state.
    pub fn is_failed(&self, venue: &str) -> bool {
        matches!(
            self.get(venue).map(VenueCatalog::status),
            Some(CatalogStatus::Failed(_))
        )
    }
}

fn sorted(mut symbols: Vec<CanonicalSymbol>) -> Vec<CanonicalSymbol> {
    symbols.sort_by(|left, right| left.symbol().cmp(right.symbol()));
    symbols.dedup_by(|left, right| left.symbol() == right.symbol());
    symbols
}

/// Keeps the adapter's canonical default order (BTC first) while dropping duplicates.
fn dedup_preserving_order(mut symbols: Vec<CanonicalSymbol>) -> Vec<CanonicalSymbol> {
    let mut seen = std::collections::BTreeSet::new();
    symbols.retain(|symbol| seen.insert(symbol.symbol().to_owned()));
    symbols
}

fn compact(text: &str) -> String {
    text.chars()
        .filter(|character| !matches!(character, '/' | '-' | '_' | ' '))
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Rank function: exact match first, then prefix matches, then substring matches.
///
/// Matching is case-insensitive across the canonical symbol, display name and base asset,
/// with '/', '-' and '_' separators ignored so "BTC/USDT", "btc-usdt" and "BTCUSDT" behave
/// the same. Within a tier results are ordered by symbol length and then alphabetically so
/// output is deterministic. An empty query lists the catalog from the start (already sorted).
pub fn rank_symbol_matches(
    symbols: &[CanonicalSymbol],
    query: &str,
    limit: usize,
) -> SymbolMatches {
    let total_symbols = symbols.len();
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        let total_matches = total_symbols;
        let selected = symbols.iter().take(limit).cloned().collect();
        return SymbolMatches {
            symbols: selected,
            total_matches,
            total_symbols,
        };
    }
    let needle_compact = compact(&needle);
    if needle_compact.is_empty() {
        return SymbolMatches {
            symbols: Vec::new(),
            total_matches: 0,
            total_symbols,
        };
    }
    let mut ranked: Vec<(u8, usize, &CanonicalSymbol)> = Vec::new();
    for symbol in symbols {
        let sym = symbol.symbol().to_ascii_lowercase();
        let display = symbol.display_name().to_ascii_lowercase();
        let base = symbol.base().to_ascii_lowercase();
        let sym_compact = compact(&sym);
        let display_compact = compact(&display);
        let base_compact = compact(&base);
        let tier = if sym == needle
            || display == needle
            || sym_compact == needle_compact
            || display_compact == needle_compact
            || (!base.is_empty() && (base == needle || base_compact == needle_compact))
        {
            Some(0u8)
        } else if sym.starts_with(&needle)
            || sym_compact.starts_with(&needle_compact)
            || display.starts_with(&needle)
            || display_compact.starts_with(&needle_compact)
            || (!base.is_empty()
                && (base.starts_with(&needle) || base_compact.starts_with(&needle_compact)))
        {
            Some(1u8)
        } else if sym.contains(&needle)
            || sym_compact.contains(&needle_compact)
            || display.contains(&needle)
            || display_compact.contains(&needle_compact)
            || (!base.is_empty()
                && (base.contains(&needle) || base_compact.contains(&needle_compact)))
        {
            Some(2u8)
        } else {
            None
        };
        if let Some(tier) = tier {
            ranked.push((tier, symbol.symbol().len(), symbol));
        }
    }
    let total_matches = ranked.len();
    ranked.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.cmp(&right.1))
            .then_with(|| left.2.symbol().cmp(right.2.symbol()))
    });
    let selected = ranked
        .into_iter()
        .take(limit)
        .map(|(_, _, symbol)| symbol.clone())
        .collect();
    SymbolMatches {
        symbols: selected,
        total_matches,
        total_symbols,
    }
}

/// Cache file path for a venue inside the workspace directory.
pub fn cache_file_path(workspace_dir: &Path, venue: &str) -> PathBuf {
    workspace_dir.join(format!("symbols-{}.cache", venue.to_ascii_lowercase()))
}

/// Serializes a venue catalog cache (plain text with a versioned header).
pub fn format_cache(venue: &str, symbols: &[CanonicalSymbol], fetched_at_ms: i64) -> String {
    let mut text =
        format!("{CACHE_HEADER_TAG}\t{CACHE_FORMAT_VERSION}\t{venue}\t{fetched_at_ms}\n");
    for symbol in symbols {
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\n",
            symbol.symbol(),
            symbol.venue_symbol(),
            symbol.display_name(),
            symbol.base(),
            symbol.quote()
        ));
    }
    text
}

/// Parses and validates a venue catalog cache file.
///
/// Returns a plain-language error for any malformed header, line, field count, timestamp or
/// symbol so callers can ignore and quarantine the file with a visible warning.
pub fn parse_cache(venue: &str, text: &str) -> Result<(Vec<CanonicalSymbol>, i64), String> {
    let mut lines = text.lines();
    let header = lines
        .next()
        .ok_or_else(|| String::from("cache file is empty"))?;
    let fields: Vec<&str> = header.split('\t').collect();
    if fields.len() != 4 || fields[0] != CACHE_HEADER_TAG || fields[1] != CACHE_FORMAT_VERSION {
        return Err(String::from("unrecognised cache header"));
    }
    if !fields[2].eq_ignore_ascii_case(venue) {
        return Err(format!(
            "cache belongs to venue '{}', expected '{venue}'",
            fields[2]
        ));
    }
    let fetched_at_ms = fields[3]
        .parse::<i64>()
        .map_err(|_| String::from("cache header timestamp is not an integer"))?;
    if fetched_at_ms <= 0 {
        return Err(String::from("cache header timestamp must be positive"));
    }
    let mut symbols = Vec::new();
    for (index, line) in lines.enumerate() {
        if line.is_empty() {
            continue;
        }
        if symbols.len() >= MAX_CACHED_SYMBOLS {
            return Err(format!(
                "cache has more than {MAX_CACHED_SYMBOLS} symbol lines"
            ));
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() != CACHE_FIELD_COUNT {
            return Err(format!(
                "cache line {} has {} fields, expected {CACHE_FIELD_COUNT}",
                index + 2,
                parts.len()
            ));
        }
        let symbol = CanonicalSymbol::new(venue, parts[0], parts[1], parts[2], parts[3], parts[4])
            .map_err(|error| format!("cache line {}: {}", index + 2, error.message()))?;
        symbols.push(symbol);
    }
    if symbols.is_empty() {
        return Err(String::from("cache has no symbol lines"));
    }
    Ok((sorted(symbols), fetched_at_ms))
}

/// Removes leftover hidden cache temp files from interrupted atomic writes.
///
/// Cache writes use a hidden `.symbols-<venue>.cache.tmp.<pid>.<ms>` sibling that is renamed
/// over `symbols-<venue>.cache`. A crash between create and rename can leave the temp file
/// behind, so startup cleanup removes every matching hidden temp file and a per-venue save
/// removes leftovers for that venue before writing. Only files matching the hidden temp pattern
/// are touched; cache and `.corrupt` files are never removed here.
fn cleanup_stale_cache_temps(workspace_dir: &Path, venue: Option<&str>) {
    let venue_prefix =
        venue.map(|venue| format!(".symbols-{}.cache.tmp.", venue.to_ascii_lowercase()));
    let Ok(entries) = fs::read_dir(workspace_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let matches = match &venue_prefix {
            Some(prefix) => name.starts_with(prefix),
            None => name.starts_with(".symbols-") && name.contains(".cache.tmp."),
        };
        if matches && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Atomically writes a venue cache (temp file, `sync_all`, rename), removing leftover hidden
/// temp files for the venue first.
pub fn save_cache_atomic(
    workspace_dir: &Path,
    venue: &str,
    symbols: &[CanonicalSymbol],
    fetched_at_ms: i64,
) -> Result<(), String> {
    fs::create_dir_all(workspace_dir).map_err(|error| format!("create directory: {error}"))?;
    cleanup_stale_cache_temps(workspace_dir, Some(venue));
    let venue_key = venue.to_ascii_uppercase();
    let text = format_cache(&venue_key, symbols, fetched_at_ms);
    let target = cache_file_path(workspace_dir, &venue_key);
    let temp = workspace_dir.join(format!(
        ".symbols-{}.cache.tmp.{}.{}",
        venue.to_ascii_lowercase(),
        std::process::id(),
        fetched_at_ms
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

/// Loads every venue cache from the workspace directory.
///
/// Missing files are normal (no warning). Leftover hidden cache temp files from interrupted
/// writes are removed. Corrupt files are quarantined as `.corrupt` and reported in warnings;
/// valid files are validated against the adapter's canonical mapping when the provider has an
/// adapter for the venue.
pub fn load_cached_catalogs(
    workspace_dir: &Path,
    provider: &dyn AdapterProvider,
    venue_catalog: &[VenueInfo],
) -> LoadedCatalogs {
    cleanup_stale_cache_temps(workspace_dir, None);
    let mut loaded = LoadedCatalogs::default();
    for info in venue_catalog {
        let venue = &info.code;
        let path = cache_file_path(workspace_dir, venue);
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                loaded.warnings.push(format!(
                    "Symbol catalog cache for {venue} could not be read and was ignored: {error}"
                ));
                continue;
            }
        };
        if metadata.len() > MAX_CACHE_FILE_BYTES {
            let detail = format!(
                "cache file is {} bytes, above the {MAX_CACHE_FILE_BYTES} byte limit",
                metadata.len()
            );
            quarantine_cache(&path, venue, &detail, &mut loaded.warnings);
            continue;
        }
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                loaded.warnings.push(format!(
                    "Symbol catalog cache for {venue} could not be read and was ignored: {error}"
                ));
                continue;
            }
        };
        let (symbols, fetched_at_ms) = match parse_cache(venue, &text) {
            Ok(parsed) => parsed,
            Err(detail) => {
                quarantine_cache(&path, venue, &detail, &mut loaded.warnings);
                continue;
            }
        };
        let symbols = match provider.adapter(venue) {
            Some(adapter) => symbols
                .into_iter()
                .filter(|symbol| adapter.canonical_symbol(symbol.symbol()).as_ref() == Some(symbol))
                .collect::<Vec<_>>(),
            None => symbols,
        };
        if symbols.is_empty() {
            quarantine_cache(
                &path,
                venue,
                "no cached symbol maps to the adapter's canonical format",
                &mut loaded.warnings,
            );
            continue;
        }
        loaded.entries.push(LoadedCatalog {
            venue: venue.clone(),
            symbols,
            fetched_at_ms,
        });
    }
    loaded
}

fn quarantine_cache(path: &Path, venue: &str, detail: &str, warnings: &mut Vec<String>) {
    let quarantine = path.with_extension("cache.corrupt");
    let _ = fs::remove_file(&quarantine);
    let quarantined = fs::rename(path, &quarantine).is_ok();
    warnings.push(format!(
        "Symbol catalog cache for {venue} was corrupt and ignored ({detail}){}",
        if quarantined {
            "; moved to symbols cache .corrupt file"
        } else {
            ""
        }
    ));
}

fn fetch_and_cache(
    provider: &dyn AdapterProvider,
    workspace_dir: &Path,
    venue: &str,
    fetched_at_ms: i64,
    cancel: &CancelToken,
) -> Result<CatalogFetchOutcome, String> {
    let adapter = provider
        .adapter(venue)
        .ok_or_else(|| format!("Venue {venue} adapter is not available."))?;
    let client = HttpClient::new();
    let symbols = adapter
        .fetch_symbols(&client, cancel)
        .map_err(|error| error.message().to_owned())?;
    if cancel.is_cancelled() {
        return Err(format!("{venue}: symbol discovery was cancelled"));
    }
    let mut valid: Vec<CanonicalSymbol> = symbols
        .into_iter()
        .filter(|symbol| {
            symbol.venue() == adapter.descriptor().venue_code()
                && adapter.canonical_symbol(symbol.symbol()).as_ref() == Some(symbol)
        })
        .collect();
    valid = sorted(valid);
    if valid.is_empty() {
        return Err(format!("{venue} returned no usable symbols"));
    }
    let cache_warning = save_cache_atomic(workspace_dir, venue, &valid, fetched_at_ms)
        .err()
        .map(|error| format!("symbol cache write failed: {error}"));
    Ok(CatalogFetchOutcome {
        symbols: valid,
        cache_warning,
    })
}

struct InFlight {
    generation: u64,
    cancel: CancelToken,
}

/// Owns background instrument-list worker threads for the app.
pub struct SymbolCatalogManager {
    sender: Sender<SymbolCatalogMessage>,
    receiver: Receiver<SymbolCatalogMessage>,
    provider: Arc<dyn AdapterProvider>,
    hook: Arc<dyn WorkHook>,
    workspace_dir: PathBuf,
    seq: u64,
    in_flight: BTreeMap<String, InFlight>,
    threads: Vec<JoinHandle<()>>,
}

impl SymbolCatalogManager {
    /// Creates the manager and its internal message channel (no threads spawned yet).
    pub fn new(
        provider: Arc<dyn AdapterProvider>,
        hook: Arc<dyn WorkHook>,
        workspace_dir: PathBuf,
    ) -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            sender,
            receiver,
            provider,
            hook,
            workspace_dir,
            seq: 1,
            in_flight: BTreeMap::new(),
            threads: Vec::new(),
        }
    }

    /// True while a refresh worker for `venue` is in flight.
    pub fn is_in_flight(&self, venue: &str) -> bool {
        self.in_flight
            .contains_key(&venue.trim().to_ascii_uppercase())
    }

    /// Number of refresh workers currently in flight.
    pub fn pending_jobs(&self) -> usize {
        self.in_flight.len()
    }

    /// Spawns one discovery worker for `venue` unless a refresh is already in flight.
    pub fn request_refresh(&mut self, venue: &str, fetched_at_ms: i64) -> Option<u64> {
        let key = venue.trim().to_ascii_uppercase();
        if self.in_flight.contains_key(&key) {
            return None;
        }
        let generation = self.seq;
        self.seq = self.seq.wrapping_add(1).max(1);
        let cancel = CancelToken::new();
        self.in_flight.insert(
            key.clone(),
            InFlight {
                generation,
                cancel: cancel.clone(),
            },
        );
        let provider = Arc::clone(&self.provider);
        let hook = Arc::clone(&self.hook);
        let sender = self.sender.clone();
        let workspace_dir = self.workspace_dir.clone();
        let venue_owned = key.clone();
        let thread_name = format!("ochart-symbols-{}", key.to_ascii_lowercase());
        let spawned = thread::Builder::new().name(thread_name).spawn(move || {
            hook.on_work(WorkKind::SymbolCatalog);
            let result = fetch_and_cache(
                provider.as_ref(),
                &workspace_dir,
                &venue_owned,
                fetched_at_ms,
                &cancel,
            );
            let _ = sender.send(SymbolCatalogMessage::Fetched {
                venue: venue_owned,
                generation,
                fetched_at_ms,
                result,
            });
        });
        match spawned {
            Ok(handle) => {
                self.threads.push(handle);
                Some(generation)
            }
            Err(error) => {
                self.in_flight.remove(&key);
                let _ = self.sender.send(SymbolCatalogMessage::Fetched {
                    venue: key,
                    generation,
                    fetched_at_ms,
                    result: Err(format!("failed to spawn symbol catalog worker: {error}")),
                });
                None
            }
        }
    }

    /// Drains finished refresh messages without blocking.
    pub fn poll(&mut self) -> Vec<SymbolCatalogMessage> {
        let messages: Vec<SymbolCatalogMessage> = self.receiver.try_iter().collect();
        for message in &messages {
            if let SymbolCatalogMessage::Fetched {
                venue, generation, ..
            } = message
                && self
                    .in_flight
                    .get(venue)
                    .is_some_and(|flight| flight.generation == *generation)
            {
                self.in_flight.remove(venue);
            }
        }
        self.threads.retain(|handle| !handle.is_finished());
        messages
    }

    /// Cancels every in-flight discovery and joins worker threads (used at app shutdown).
    pub fn shutdown_and_join(&mut self) {
        for flight in self.in_flight.values() {
            flight.cancel.cancel();
        }
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
        self.in_flight.clear();
    }
}

impl Drop for SymbolCatalogManager {
    fn drop(&mut self) {
        for flight in self.in_flight.values() {
            flight.cancel.cancel();
        }
        let _ = self.threads.drain(..);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbol(venue: &str, name: &str, display: &str, base: &str, quote: &str) -> CanonicalSymbol {
        CanonicalSymbol::new(venue, name, name, display, base, quote).expect("symbol")
    }

    fn catalog() -> Vec<CanonicalSymbol> {
        let mut symbols = vec![
            symbol("BINANCE", "BTCUSDT", "BTC/USDT", "BTC", "USDT"),
            symbol("BINANCE", "ETHUSDT", "ETH/USDT", "ETH", "USDT"),
            symbol("BINANCE", "ETHBTC", "ETH/BTC", "ETH", "BTC"),
            symbol("BINANCE", "PEPEUSDT", "PEPE/USDT", "PEPE", "USDT"),
            symbol("BINANCE", "WETHUSDT", "WETH/USDT", "WETH", "USDT"),
            symbol("BINANCE", "XETHUSDT", "XETH/USDT", "XETH", "USDT"),
            symbol("BINANCE", "USDTTRY", "USDT/TRY", "USDT", "TRY"),
        ];
        symbols.sort_by(|left, right| left.symbol().cmp(right.symbol()));
        symbols
    }

    #[test]
    fn ranking_orders_exact_then_prefix_then_contains() {
        let symbols = catalog();
        // "ETH" is the exact base of ETHUSDT and ETHBTC, a prefix of none? ETHUSDT/ETHBTC
        // both have base ETH (exact tier), ordered by symbol length then alphabetically.
        let matches = rank_symbol_matches(&symbols, "ETH", 10);
        let names: Vec<&str> = matches.symbols.iter().map(|s| s.symbol()).collect();
        assert_eq!(names, vec!["ETHBTC", "ETHUSDT", "WETHUSDT", "XETHUSDT"]);
        assert_eq!(matches.total_matches, 4);
        assert_eq!(matches.total_symbols, symbols.len());
        // The two exact-base matches rank ahead of the contains-only ones.
        assert!(
            names.iter().position(|n| *n == "ETHBTC").unwrap()
                < names.iter().position(|n| *n == "WETHUSDT").unwrap()
        );
    }

    #[test]
    fn ranking_prefers_exact_symbol_and_handles_separators() {
        let symbols = catalog();
        let exact = rank_symbol_matches(&symbols, "btcusdt", 10);
        assert_eq!(exact.symbols[0].symbol(), "BTCUSDT");
        let display = rank_symbol_matches(&symbols, "BTC/USDT", 10);
        assert_eq!(display.symbols[0].symbol(), "BTCUSDT");
        let compacted = rank_symbol_matches(&symbols, "pepe/usdt", 10);
        assert_eq!(compacted.symbols[0].symbol(), "PEPEUSDT");
        let usdt_quote = rank_symbol_matches(&symbols, "USDT", 10);
        // USDTTRY has base USDT (exact tier) and symbol prefix; ETHBTC has no USDT.
        assert_eq!(usdt_quote.symbols[0].symbol(), "USDTTRY");
        assert!(usdt_quote.symbols.iter().any(|s| s.symbol() == "BTCUSDT"));
        assert!(!usdt_quote.symbols.iter().any(|s| s.symbol() == "ETHBTC"));
        for bad in ["", "   "] {
            let empty = rank_symbol_matches(&symbols, bad, 3);
            assert_eq!(empty.symbols.len(), 3);
            assert_eq!(empty.total_matches, symbols.len());
        }
        let slashes = rank_symbol_matches(&symbols, "///", 10);
        assert!(slashes.symbols.is_empty());
        assert_eq!(slashes.total_matches, 0);
        assert!(rank_symbol_matches(&symbols, "zzz", 10).symbols.is_empty());
    }

    #[test]
    fn ranking_caps_results_and_reports_total_matches() {
        let symbols: Vec<CanonicalSymbol> = (0..1200)
            .map(|index| {
                let name = format!("SYM{index:04}USDT");
                symbol(
                    "BINANCE",
                    &name,
                    &format!("SYM{index:04}/USDT"),
                    &format!("SYM{index:04}"),
                    "USDT",
                )
            })
            .collect();
        let matches = rank_symbol_matches(&symbols, "SYM", SYMBOL_RESULT_LIMIT);
        assert_eq!(matches.symbols.len(), SYMBOL_RESULT_LIMIT);
        assert_eq!(matches.total_matches, 1200);
        assert_eq!(matches.total_symbols, 1200);
        let first = rank_symbol_matches(&symbols, "SYM0042", SYMBOL_RESULT_LIMIT);
        assert_eq!(first.symbols[0].symbol(), "SYM0042USDT");
        assert_eq!(first.total_matches, 1);
        let all = rank_symbol_matches(&symbols, "", SYMBOL_RESULT_LIMIT);
        assert_eq!(all.symbols.len(), SYMBOL_RESULT_LIMIT);
        assert_eq!(all.total_matches, 1200);
    }

    #[test]
    fn cache_round_trips_and_rejects_corruption() {
        let symbols = catalog();
        let text = format_cache("BINANCE", &symbols, 1_767_277_925_000);
        let (parsed, fetched_at) = parse_cache("BINANCE", &text).expect("parse cache");
        assert_eq!(parsed, symbols);
        assert_eq!(fetched_at, 1_767_277_925_000);

        let cases = [
            String::new(),
            String::from("garbage"),
            text.replace("v1", "v2"),
            text.replace("BINANCE\t1767", "BYBIT\t1767"),
            text.replace("1767277925000", "not-a-number"),
            text.replace("1767277925000", "0"),
            text.replacen("PEPEUSDT", "PEPE USDT", 1),
            format!("{text}broken\tline\n"),
            format!("{text}ONLYONE\n"),
        ];
        for case in cases {
            assert!(parse_cache("BINANCE", &case).is_err(), "accepted: {case:?}");
        }
        // Header only (no symbol lines) is corrupt.
        let header_only =
            format!("{CACHE_HEADER_TAG}\t{CACHE_FORMAT_VERSION}\tBINANCE\t1767277925000\n");
        assert!(parse_cache("BINANCE", &header_only).is_err());
    }

    #[test]
    fn oversized_cache_file_is_quarantined_with_a_warning() {
        struct NoAdapters;
        impl AdapterProvider for NoAdapters {
            fn adapter(
                &self,
                _venue: &str,
            ) -> Option<std::sync::Arc<dyn ochart_adapters::VenueAdapter>> {
                None
            }
        }
        let info = vec![VenueInfo {
            code: String::from("BINANCE"),
            display_name: String::from("Binance"),
            attribution: String::new(),
            terms_class: String::new(),
            terms_snapshot: String::new(),
            docs_url: String::new(),
            local_use_notice: String::new(),
            history_note: String::new(),
            rate_limit: String::new(),
            symbols: vec![String::from("BTCUSDT")],
            supports_history: true,
            supports_live: true,
        }];
        let dir = std::env::temp_dir().join(format!(
            "ochart-symbol-cache-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        let cache = cache_file_path(&dir, "BINANCE");
        let oversized = vec![b'x'; usize::try_from(MAX_CACHE_FILE_BYTES).unwrap_or(0) + 1];
        fs::write(&cache, oversized).expect("write oversized cache");
        let loaded = load_cached_catalogs(&dir, &NoAdapters, &info);
        assert!(loaded.entries.is_empty());
        assert_eq!(loaded.warnings.len(), 1);
        assert!(
            loaded.warnings[0].contains("byte limit"),
            "{:?}",
            loaded.warnings
        );
        assert!(
            loaded.warnings[0].contains("corrupt"),
            "{:?}",
            loaded.warnings
        );
        assert!(!cache.exists());
        assert!(dir.join("symbols-binance.cache.corrupt").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_cache_temp_files_are_cleaned_on_load_and_save() {
        struct NoAdapters;
        impl AdapterProvider for NoAdapters {
            fn adapter(
                &self,
                _venue: &str,
            ) -> Option<std::sync::Arc<dyn ochart_adapters::VenueAdapter>> {
                None
            }
        }
        let info = vec![VenueInfo {
            code: String::from("BINANCE"),
            display_name: String::from("Binance"),
            attribution: String::new(),
            terms_class: String::new(),
            terms_snapshot: String::new(),
            docs_url: String::new(),
            local_use_notice: String::new(),
            history_note: String::new(),
            rate_limit: String::new(),
            symbols: vec![String::from("BTCUSDT")],
            supports_history: true,
            supports_live: true,
        }];
        let dir = std::env::temp_dir().join(format!(
            "ochart-symbol-cache-temp-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        let stale_binance = dir.join(".symbols-binance.cache.tmp.999999.1000");
        let stale_bybit = dir.join(".symbols-bybit.cache.tmp.999999.2000");
        let unrelated_hidden = dir.join(".symbols-notes.tmp");
        let unrelated_visible = dir.join("symbols-binance.cache.tmp");
        for path in [
            &stale_binance,
            &stale_bybit,
            &unrelated_hidden,
            &unrelated_visible,
        ] {
            fs::write(path, b"partial").expect("write stale temp");
        }
        let loaded = load_cached_catalogs(&dir, &NoAdapters, &info);
        assert!(loaded.entries.is_empty());
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        assert!(
            !stale_binance.exists() && !stale_bybit.exists(),
            "startup cleanup removes hidden cache temp files"
        );
        assert!(unrelated_hidden.exists(), "unrelated hidden file kept");
        assert!(unrelated_visible.exists(), "visible cache-like file kept");

        // A per-venue save removes only that venue's leftover temp files.
        fs::write(&stale_binance, b"partial").expect("stale binance temp");
        fs::write(&stale_bybit, b"partial").expect("stale bybit temp");
        save_cache_atomic(&dir, "BINANCE", &catalog(), 2_000).expect("save cache");
        assert!(cache_file_path(&dir, "BINANCE").exists());
        assert!(
            !stale_binance.exists(),
            "save cleans the venue's stale temp"
        );
        assert!(
            stale_bybit.exists(),
            "other venue temp is left for its own cleanup"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_applies_cache_live_failure_and_status_text() {
        let info = vec![VenueInfo {
            code: String::from("BINANCE"),
            display_name: String::from("Binance"),
            attribution: String::new(),
            terms_class: String::new(),
            terms_snapshot: String::new(),
            docs_url: String::new(),
            local_use_notice: String::new(),
            history_note: String::new(),
            rate_limit: String::new(),
            symbols: vec![String::from("BTCUSDT"), String::from("ETHUSDT")],
            supports_history: true,
            supports_live: true,
        }];
        let mut store = SymbolCatalogStore::from_venue_info(&info);
        let entry = store.get("binance").expect("entry");
        assert_eq!(entry.source(), CatalogSource::Default);
        assert_eq!(*entry.status(), CatalogStatus::Idle);
        assert!(entry.needs_refresh(1_000));
        assert!(entry.wants_auto_refresh(1_000));

        store.apply_cache("BINANCE", catalog(), 1_000);
        let entry = store.get("BINANCE").expect("entry");
        assert_eq!(entry.source(), CatalogSource::Cache);
        assert_eq!(*entry.status(), CatalogStatus::Ready);
        assert!(!entry.needs_refresh(1_000 + SYMBOL_CATALOG_TTL_MS));
        assert!(entry.needs_refresh(1_000 + SYMBOL_CATALOG_TTL_MS + 1));
        assert!(entry.contains("PEPEUSDT"));
        assert!(store.status_text("BINANCE").contains("cached symbols"));

        store.begin_refresh("BINANCE");
        let entry = store.get("BINANCE").expect("entry");
        assert_eq!(*entry.status(), CatalogStatus::Loading);
        assert_eq!(entry.symbol_count(), catalog().len());
        assert!(store.status_text("BINANCE").contains("refreshing..."));

        store.apply_failed("BINANCE", String::from("HTTP status 503"));
        let entry = store.get("BINANCE").expect("entry");
        assert_eq!(entry.source(), CatalogSource::Cache);
        assert_eq!(entry.symbol_count(), catalog().len());
        assert!(entry.contains("PEPEUSDT"));
        assert!(!entry.wants_auto_refresh(1_000 + SYMBOL_CATALOG_TTL_MS + 1));
        assert!(store.is_failed("BINANCE"));
        let text = store.status_text("BINANCE");
        assert!(text.contains("refresh failed: HTTP status 503"), "{text}");

        store.apply_fetched(
            "BINANCE",
            catalog(),
            2_000,
            Some(String::from("cache write failed")),
        );
        let entry = store.get("BINANCE").expect("entry");
        assert_eq!(entry.source(), CatalogSource::Live);
        assert_eq!(*entry.status(), CatalogStatus::Ready);
        assert_eq!(entry.warning(), Some("cache write failed"));
        assert!(store.status_text("BINANCE").contains("live symbols"));
    }
}
