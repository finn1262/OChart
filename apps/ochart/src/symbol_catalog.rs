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

use ochart_adapters::{
    AssetClass, CanonicalSymbol, ContractStyle, ExchangeType, Expiry, MarketType, VolumeUnit,
};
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
/// Maximum simultaneous background instrument-list workers (bounded concurrency; extra
/// venues wait for the next tick as slots free).
pub const MAX_SYMBOL_REFRESH_CONCURRENCY: usize = 3;
/// Maximum symbols accepted from one cache file.
const MAX_CACHED_SYMBOLS: usize = 100_000;
/// Maximum accepted cache file size before parsing (bytes); 100,000 v3 lines are about
/// 12 MiB, so 16 MiB leaves headroom while still rejecting hostile files before reading.
const MAX_CACHE_FILE_BYTES: u64 = 16 * 1024 * 1024;
const CACHE_HEADER_TAG: &str = "ochart-symbol-cache";
const CACHE_FORMAT_VERSION: &str = "v3";
const CACHE_FORMAT_VERSION_V1: &str = "v1";
const CACHE_FORMAT_VERSION_V2: &str = "v2";
const CACHE_FIELD_COUNT_V1: usize = 5;
const CACHE_FIELD_COUNT_V2: usize = 7;
const CACHE_FIELD_COUNT_V3: usize = 11;

/// Line layout accepted by the cache parser (header version selects field count).
#[derive(Clone, Copy, PartialEq, Eq)]
enum CacheFormat {
    /// Five fields: spot metadata only.
    V1,
    /// Seven fields: adds market type and description.
    V2,
    /// Eleven fields: adds expiry, contract style, volume unit and contract size.
    V3,
}

impl CacheFormat {
    const fn field_count(self) -> usize {
        match self {
            Self::V1 => CACHE_FIELD_COUNT_V1,
            Self::V2 => CACHE_FIELD_COUNT_V2,
            Self::V3 => CACHE_FIELD_COUNT_V3,
        }
    }
}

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
    asset_class: AssetClass,
    exchange_type: ExchangeType,
    symbols: Vec<CanonicalSymbol>,
    source: CatalogSource,
    status: CatalogStatus,
    fetched_at_ms: Option<i64>,
    warning: Option<String>,
}

impl VenueCatalog {
    fn new(
        venue: &str,
        asset_class: AssetClass,
        exchange_type: ExchangeType,
        symbols: Vec<CanonicalSymbol>,
    ) -> Self {
        Self {
            venue: venue.to_owned(),
            asset_class,
            exchange_type,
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

    /// Asset class carried by the venue descriptor.
    pub const fn asset_class(&self) -> AssetClass {
        self.asset_class
    }

    /// Exchange type (CEX/DEX) carried by the venue descriptor.
    pub const fn exchange_type(&self) -> ExchangeType {
        self.exchange_type
    }

    /// Symbols currently held (sorted and deduplicated by full instrument identity).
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

/// One ranked row of the combined multi-source symbol search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogRow {
    venue: String,
    symbol: CanonicalSymbol,
}

impl CatalogRow {
    fn new(venue: &str, symbol: &CanonicalSymbol) -> Self {
        Self {
            venue: venue.to_owned(),
            symbol: symbol.clone(),
        }
    }

    /// Venue code the row belongs to (for example `BINANCE`).
    pub fn venue(&self) -> &str {
        &self.venue
    }

    /// Canonical symbol metadata (ticker, description, market type, ...).
    pub fn symbol(&self) -> &CanonicalSymbol {
        &self.symbol
    }

    /// Ticker shown in bold at the start of the row.
    pub fn ticker(&self) -> &str {
        self.symbol.symbol()
    }

    /// Human-readable description shown under the ticker.
    pub fn description(&self) -> &str {
        self.symbol.description()
    }

    /// Market type badge shown next to the description.
    pub fn market_type(&self) -> MarketType {
        self.symbol.market_type()
    }
}

/// UI-thread store of per-venue catalogs plus ranked search and status text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SymbolCatalogStore {
    venues: BTreeMap<String, VenueCatalog>,
    revision: u64,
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
                VenueCatalog::new(
                    &info.code,
                    info.asset_class,
                    info.exchange_type,
                    dedup_preserving_order(symbols),
                ),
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
                        VenueCatalog::new(
                            &info.code,
                            info.asset_class,
                            info.exchange_type,
                            dedup_preserving_order(defaults),
                        ),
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
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Marks a background refresh as in flight for `venue`, keeping held symbols searchable.
    pub fn begin_refresh(&mut self, venue: &str) {
        if let Some(entry) = self.venues.get_mut(&Self::key(venue)) {
            entry.status = CatalogStatus::Loading;
            self.revision = self.revision.wrapping_add(1);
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
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Applies a failed background refresh, keeping the previously held symbols.
    pub fn apply_failed(&mut self, venue: &str, message: String) {
        if let Some(entry) = self.venues.get_mut(&Self::key(venue)) {
            entry.status = CatalogStatus::Failed(message);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Monotonic counter bumped whenever a catalog list or status changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Venue codes in catalog order (alphabetical by code).
    pub fn venues(&self) -> Vec<String> {
        self.venues.keys().cloned().collect()
    }

    /// Short visible notices for sources whose last refresh failed.
    ///
    /// One notice per failed venue with the venue display-independent code and a concise
    /// error; previously held symbols stay searchable and other venues are unaffected.
    pub fn failed_source_notices(&self) -> Vec<String> {
        self.venues
            .iter()
            .filter_map(|(venue, entry)| match entry.status() {
                CatalogStatus::Failed(message) => {
                    let short = message.lines().next().unwrap_or(message).trim();
                    Some(format!("{venue}: {short}"))
                }
                _ => None,
            })
            .collect()
    }

    /// Total symbols held across every venue (all sources).
    pub fn total_symbols(&self) -> usize {
        self.venues.values().map(VenueCatalog::symbol_count).sum()
    }

    /// Market types present across all venues (or one source), in fixed display order
    /// (Spot, Perp, Future).
    pub fn market_types_present(&self, source: Option<&str>) -> Vec<MarketType> {
        let mut present = [false; 3];
        for (venue, entry) in &self.venues {
            if source.is_some_and(|filter| !venue.eq_ignore_ascii_case(filter.trim())) {
                continue;
            }
            for symbol in &entry.symbols {
                present[match symbol.market_type() {
                    MarketType::Spot => 0,
                    MarketType::Perpetual => 1,
                    MarketType::Future => 2,
                }] = true;
            }
        }
        [MarketType::Spot, MarketType::Perpetual, MarketType::Future]
            .into_iter()
            .zip(present)
            .filter_map(|(kind, seen)| seen.then_some(kind))
            .collect()
    }

    /// Combined multi-source search across every venue catalog.
    ///
    /// Rows from the same ticker on different venues stay separate. Exact ticker matches
    /// (symbol, display pair, base asset or description, separators ignored) rank first
    /// across all sources, then prefix matches, then substring matches over the symbol,
    /// display pair, base asset and description. Within a tier rows order by ticker length,
    /// ticker alphabetically and then venue code, so the output is deterministic. An empty
    /// or whitespace-only query lists every row allowed by the filters in venue-code then
    /// ticker order (sorted catalog order) without any result cap.
    pub fn search_all(
        &self,
        query: &str,
        source: Option<&str>,
        market_type: Option<MarketType>,
    ) -> Vec<CatalogRow> {
        let venue_allowed = |venue: &str| {
            source.is_none_or(|filter| {
                let filter = filter.trim();
                filter.is_empty() || venue.eq_ignore_ascii_case(filter)
            })
        };
        let symbol_allowed =
            |symbol: &CanonicalSymbol| market_type.is_none_or(|kind| symbol.market_type() == kind);
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            let mut rows = Vec::new();
            for (venue, entry) in &self.venues {
                if !venue_allowed(venue) {
                    continue;
                }
                for symbol in &entry.symbols {
                    if symbol_allowed(symbol) {
                        rows.push(CatalogRow::new(venue, symbol));
                    }
                }
            }
            return rows;
        }
        let needle_compact = compact(&needle);
        if needle_compact.is_empty() {
            return Vec::new();
        }
        let mut ranked: Vec<(u8, usize, &str, &str, &CanonicalSymbol)> = Vec::new();
        for (venue, entry) in &self.venues {
            if !venue_allowed(venue) {
                continue;
            }
            for symbol in &entry.symbols {
                if !symbol_allowed(symbol) {
                    continue;
                }
                let sym = symbol.symbol().to_ascii_lowercase();
                let display = symbol.display_name().to_ascii_lowercase();
                let base = symbol.base().to_ascii_lowercase();
                let description = symbol.description().to_ascii_lowercase();
                let sym_compact = compact(&sym);
                let display_compact = compact(&display);
                let base_compact = compact(&base);
                let description_compact = compact(&description);
                let exact = sym == needle
                    || sym_compact == needle_compact
                    || display == needle
                    || display_compact == needle_compact
                    || description == needle
                    || description_compact == needle_compact
                    || (!base.is_empty() && (base == needle || base_compact == needle_compact));
                let prefix = sym.starts_with(&needle)
                    || sym_compact.starts_with(&needle_compact)
                    || display.starts_with(&needle)
                    || display_compact.starts_with(&needle_compact)
                    || description.starts_with(&needle)
                    || description_compact.starts_with(&needle_compact)
                    || (!base.is_empty()
                        && (base.starts_with(&needle)
                            || base_compact.starts_with(&needle_compact)));
                let contains = sym.contains(&needle)
                    || sym_compact.contains(&needle_compact)
                    || display.contains(&needle)
                    || display_compact.contains(&needle_compact)
                    || description.contains(&needle)
                    || description_compact.contains(&needle_compact)
                    || (!base.is_empty()
                        && (base.contains(&needle) || base_compact.contains(&needle_compact)));
                let tier = if exact {
                    0
                } else if prefix {
                    1
                } else if contains {
                    2
                } else {
                    continue;
                };
                ranked.push((tier, symbol.symbol().len(), venue, symbol.symbol(), symbol));
            }
        }
        ranked.sort_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then_with(|| left.1.cmp(&right.1))
                .then_with(|| left.3.cmp(right.3))
                .then_with(|| left.2.cmp(right.2))
        });
        ranked
            .into_iter()
            .map(|(_, _, venue, _, symbol)| CatalogRow::new(venue, symbol))
            .collect()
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

/// Full identity of one catalog row, so spot and perpetual instruments sharing a ticker
/// remain distinct rows. Contract size is hashed by bit pattern because construction rejects
/// NaN values, making this tuple Ord and Eq.
type IdentityKey<'a> = (
    &'a str,
    MarketType,
    Option<Expiry>,
    ContractStyle,
    VolumeUnit,
    Option<u64>,
);

fn identity_key(symbol: &CanonicalSymbol) -> IdentityKey<'_> {
    (
        symbol.symbol(),
        symbol.market_type(),
        symbol.expiry(),
        symbol.contract_style(),
        symbol.volume_unit(),
        symbol.contract_size().map(f64::to_bits),
    )
}

fn sorted(mut symbols: Vec<CanonicalSymbol>) -> Vec<CanonicalSymbol> {
    symbols.sort_by(|left, right| identity_key(left).cmp(&identity_key(right)));
    symbols.dedup_by(|left, right| identity_key(left) == identity_key(right));
    symbols
}

/// Keeps the adapter's canonical default order (BTC first) while dropping duplicate identities.
fn dedup_preserving_order(mut symbols: Vec<CanonicalSymbol>) -> Vec<CanonicalSymbol> {
    let mut seen = std::collections::BTreeSet::new();
    symbols.retain(|symbol| {
        let (ticker, market_type, expiry, style, unit, size) = identity_key(symbol);
        seen.insert((ticker.to_owned(), market_type, expiry, style, unit, size))
    });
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

/// Serializes a venue catalog cache (plain text, header + one line per symbol).
///
/// Format v3 keeps the v1 header shape (`ochart-symbol-cache\tv3\tVENUE\tfetched_at_ms`)
/// and stores eleven tab-separated fields per line: symbol, venue symbol, display name,
/// base, quote, market type id (`spot`, `perp`, `future`), description, expiry (`YYYY-MM-DD`
/// or empty), contract style id, volume unit id and contract size (finite positive float or
/// empty). Legacy v1 (spot only) and v2 (market type + description, no derivative contract
/// metadata) files remain readable.
pub fn format_cache(venue: &str, symbols: &[CanonicalSymbol], fetched_at_ms: i64) -> String {
    let mut text =
        format!("{CACHE_HEADER_TAG}\t{CACHE_FORMAT_VERSION}\t{venue}\t{fetched_at_ms}\n");
    for symbol in symbols {
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            symbol.symbol(),
            symbol.venue_symbol(),
            symbol.display_name(),
            symbol.base(),
            symbol.quote(),
            symbol.market_type().id(),
            symbol.description(),
            symbol
                .expiry()
                .map_or(String::new(), |expiry| expiry.to_string()),
            symbol.contract_style().id(),
            symbol.volume_unit().id(),
            symbol
                .contract_size()
                .map_or(String::new(), |size| size.to_string())
        ));
    }
    text
}

/// Parses and validates a venue catalog cache file (v3, or legacy v2/v1 files).
///
/// v1 lines carry symbol, venue symbol, display name, base and quote and load as Spot/None;
/// the caller upgrades market types/descriptions from the adapter when available. v2 adds
/// market type and description; v3 adds expiry, contract style, volume unit and contract size.
/// Returns a plain-language error for any malformed header, line, field count, timestamp or
/// symbol so callers can ignore and quarantine the file with a visible warning.
pub fn parse_cache(venue: &str, text: &str) -> Result<(Vec<CanonicalSymbol>, i64), String> {
    let mut lines = text.lines();
    let header = lines
        .next()
        .ok_or_else(|| String::from("cache file is empty"))?;
    let fields: Vec<&str> = header.split('\t').collect();
    if fields.len() != 4 || fields[0] != CACHE_HEADER_TAG {
        return Err(String::from("unrecognised cache header"));
    }
    let format = match fields[1] {
        CACHE_FORMAT_VERSION => CacheFormat::V3,
        CACHE_FORMAT_VERSION_V2 => CacheFormat::V2,
        CACHE_FORMAT_VERSION_V1 => CacheFormat::V1,
        _ => return Err(String::from("unrecognised cache header")),
    };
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
    let field_count = format.field_count();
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
        if parts.len() != field_count {
            return Err(format!(
                "cache line {} has {} fields, expected {field_count}",
                index + 2,
                parts.len()
            ));
        }
        let line_no = index + 2;
        let symbol = match format {
            CacheFormat::V1 => {
                CanonicalSymbol::new(venue, parts[0], parts[1], parts[2], parts[3], parts[4])
                    .map_err(|error| format!("cache line {line_no}: {}", error.message()))?
            }
            CacheFormat::V2 => {
                let market_type = parse_market_type(parts[5], line_no)?;
                CanonicalSymbol::new_with_metadata(
                    venue,
                    parts[0],
                    parts[1],
                    parts[2],
                    parts[3],
                    parts[4],
                    parts[6],
                    market_type,
                )
                .map_err(|error| format!("cache line {line_no}: {}", error.message()))?
            }
            CacheFormat::V3 => {
                let market_type = parse_market_type(parts[5], line_no)?;
                let expiry = if parts[7].is_empty() {
                    None
                } else {
                    Some(Expiry::parse(parts[7]).map_err(|error| {
                        format!(
                            "cache line {line_no}: invalid expiry '{}': {error}",
                            parts[7]
                        )
                    })?)
                };
                let contract_style = ContractStyle::from_id(parts[8]).ok_or_else(|| {
                    format!(
                        "cache line {line_no}: unknown contract style '{}'",
                        parts[8]
                    )
                })?;
                let volume_unit = VolumeUnit::from_id(parts[9]).ok_or_else(|| {
                    format!("cache line {line_no}: unknown volume unit '{}'", parts[9])
                })?;
                let contract_size = if parts[10].is_empty() {
                    None
                } else {
                    let size = parts[10].parse::<f64>().map_err(|_| {
                        format!(
                            "cache line {line_no}: invalid contract size '{}'",
                            parts[10]
                        )
                    })?;
                    if !size.is_finite() || size <= 0.0 {
                        return Err(format!(
                            "cache line {line_no}: contract size must be finite and positive"
                        ));
                    }
                    Some(size)
                };
                CanonicalSymbol::for_instrument(
                    venue,
                    parts[0],
                    parts[1],
                    parts[2],
                    parts[3],
                    parts[4],
                    parts[6],
                    market_type,
                    expiry,
                    contract_style,
                    volume_unit,
                    contract_size,
                )
                .map_err(|error| format!("cache line {line_no}: {}", error.message()))?
            }
        };
        symbols.push(symbol);
    }
    if symbols.is_empty() {
        return Err(String::from("cache has no symbol lines"));
    }
    Ok((sorted(symbols), fetched_at_ms))
}

fn parse_market_type(text: &str, line_no: usize) -> Result<MarketType, String> {
    MarketType::from_id(text)
        .ok_or_else(|| format!("cache line {line_no}: unknown market type '{text}'"))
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
        // Validate core identity fields against the adapter's canonical mapping. v3/v2 lines
        // keep their stored metadata (market type, derivative fields, description,
        // venue-native identifier); legacy v1 lines carried no metadata, so upgrade them from
        // the adapter's canonical mapping while preserving their stored venue-native identifier
        // when valid.
        let legacy_v1 = text
            .lines()
            .next()
            .and_then(|header| header.split('\t').nth(1))
            == Some(CACHE_FORMAT_VERSION_V1);
        let symbols = match provider.adapter(venue) {
            Some(adapter) => symbols
                .into_iter()
                .filter_map(|symbol| {
                    let canonical = adapter.canonical_symbol(symbol.symbol())?;
                    if !symbol.matches_canonical_identity(&canonical) {
                        return None;
                    }
                    if legacy_v1 {
                        Some(
                            canonical
                                .with_venue_symbol(symbol.venue_symbol())
                                .unwrap_or(canonical),
                        )
                    } else {
                        Some(symbol)
                    }
                })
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
                && adapter
                    .canonical_symbol(symbol.symbol())
                    .is_some_and(|mapped| symbol.matches_canonical_identity(&mapped))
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

    /// True when another background refresh worker may start without exceeding
    /// [`MAX_SYMBOL_REFRESH_CONCURRENCY`].
    pub fn has_capacity(&self) -> bool {
        self.in_flight.len() < MAX_SYMBOL_REFRESH_CONCURRENCY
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

        assert!(
            text.starts_with("ochart-symbol-cache\tv3\tBINANCE\t1767277925000\n"),
            "v3 header: {text}"
        );
        assert!(text.contains("\tspot\tBTC / USDT\t\tspot\tbase\t\n"));
        let cases = [
            String::new(),
            String::from("garbage"),
            text.replace("v3", "v4"),
            text.replace("v3", "v2"),
            text.replace("v3", "v1"),
            text.replace("BINANCE\t1767", "BYBIT\t1767"),
            text.replace("1767277925000", "not-a-number"),
            text.replace("1767277925000", "0"),
            text.replacen("PEPEUSDT", "PEPE USDT", 1),
            text.replace("\tspot\t", "\toption\t"),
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
    fn cache_v1_and_v2_migrate_to_spot_defaults_and_v3_round_trips_full_metadata() {
        let symbols = catalog();
        // A legacy v1 cache carries five fields per line: symbol, venue symbol, display,
        // base and quote. It loads as Spot with no expiry or derivative contract metadata.
        let mut v1 = String::from("ochart-symbol-cache\tv1\tBINANCE\t1767277925000\n");
        for symbol in &symbols {
            v1.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\n",
                symbol.symbol(),
                symbol.venue_symbol(),
                symbol.display_name(),
                symbol.base(),
                symbol.quote()
            ));
        }
        let (parsed_v1, fetched_v1) = parse_cache("BINANCE", &v1).expect("v1 cache parses");
        assert_eq!(parsed_v1, symbols);
        assert_eq!(fetched_v1, 1_767_277_925_000);
        assert!(parsed_v1.iter().all(|symbol| {
            symbol.market_type() == MarketType::Spot
                && symbol.expiry().is_none()
                && symbol.contract_style() == ContractStyle::Spot
                && symbol.volume_unit() == VolumeUnit::BaseAsset
                && symbol.contract_size().is_none()
        }));
        // A v3 header with v1/v2 lines (or the reverse) is corrupt.
        let v3_lines = format_cache("BINANCE", &symbols, 1_767_277_925_000);
        assert!(parse_cache("BINANCE", &v3_lines.replacen("\tv3\t", "\tv1\t", 1)).is_err());
        assert!(parse_cache("BINANCE", &v3_lines.replacen("\tv3\t", "\tv2\t", 1)).is_err());

        // Legacy v2 keeps its stored market type and description but defaults expiry and
        // contract metadata.
        let perp = CanonicalSymbol::new_with_metadata(
            "DERIBIT",
            "BTC-PERPETUAL",
            "BTC-PERPETUAL",
            "BTC-PERPETUAL",
            "BTC",
            "USD",
            "BTC Perpetual",
            MarketType::Perpetual,
        )
        .expect("perp");
        let v2 = format!(
            "ochart-symbol-cache\tv2\tDERIBIT\t42\n{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            perp.symbol(),
            perp.venue_symbol(),
            perp.display_name(),
            perp.base(),
            perp.quote(),
            perp.market_type().id(),
            perp.description()
        );
        let (parsed_v2, fetched_v2) = parse_cache("DERIBIT", &v2).expect("v2 cache parses");
        assert_eq!(fetched_v2, 42);
        assert_eq!(parsed_v2, vec![perp.clone()]);
        assert_eq!(parsed_v2[0].market_type(), MarketType::Perpetual);
        assert!(parsed_v2[0].expiry().is_none());

        // v3 round-trips expiry, contract style, volume unit and contract size.
        let inverse_future = CanonicalSymbol::for_instrument(
            "DERIBIT",
            "BTC-27MAR26",
            "BTC-27MAR26",
            "BTC-27MAR26",
            "BTC",
            "",
            "BTC 27MAR26 Future",
            MarketType::Future,
            Some(Expiry::parse("2026-03-27").expect("expiry")),
            ContractStyle::Inverse,
            VolumeUnit::Contracts,
            Some(100.0),
        )
        .expect("inverse future");
        let text = format_cache("DERIBIT", &[perp.clone(), inverse_future.clone()], 42);
        let (parsed, fetched) = parse_cache("DERIBIT", &text).expect("v3 parses");
        assert_eq!(fetched, 42);
        assert_eq!(parsed, sorted(vec![perp, inverse_future]));
        let future = parsed
            .iter()
            .find(|symbol| symbol.market_type() == MarketType::Future)
            .expect("future");
        assert_eq!(
            future.expiry(),
            Some(Expiry::parse("2026-03-27").expect("expiry"))
        );
        assert_eq!(future.contract_style(), ContractStyle::Inverse);
        assert_eq!(future.volume_unit(), VolumeUnit::Contracts);
        assert_eq!(future.contract_size(), Some(100.0));
        for bad in [
            text.replacen("\t2026-03-27\t", "\t2026-02-30\t", 1),
            text.replacen("\tinverse\t", "\toption\t", 1),
            text.replacen("\tcontracts\t", "\tunknown\t", 1),
            text.replacen("\t100\n", "\t-5\n", 1),
            text.replacen("\t100\n", "\tNaN\n", 1),
        ] {
            assert_ne!(bad, text, "replacement did not match");
            assert!(parse_cache("DERIBIT", &bad).is_err(), "accepted: {bad:?}");
        }
    }

    #[test]
    fn catalog_dedupe_and_sort_use_full_instrument_identity() {
        let spot = CanonicalSymbol::new_with_metadata(
            "BINANCE",
            "BTCUSDT",
            "BTCUSDT",
            "BTC/USDT",
            "BTC",
            "USDT",
            "BTC / USDT",
            MarketType::Spot,
        )
        .expect("spot");
        let perp = CanonicalSymbol::new_with_metadata(
            "BINANCE",
            "BTCUSDT",
            "BTCUSDT",
            "BTC/USDT",
            "BTC",
            "USDT",
            "BTC Perpetual",
            MarketType::Perpetual,
        )
        .expect("perp");
        let merged = sorted(vec![perp.clone(), spot.clone(), spot.clone(), perp.clone()]);
        assert_eq!(
            merged.len(),
            2,
            "spot and perp with one ticker stay distinct"
        );
        assert_eq!(merged[0], spot);
        assert_eq!(merged[1], perp);

        let defaults = dedup_preserving_order(vec![perp.clone(), spot.clone(), perp.clone()]);
        assert_eq!(defaults, vec![perp, spot]);

        let cache = format_cache("BINANCE", &merged, 42);
        let (parsed, _) = parse_cache("BINANCE", &cache).expect("cache parses");
        assert_eq!(parsed, merged);
    }

    fn venue_info(code: &str) -> VenueInfo {
        VenueInfo {
            code: code.to_owned(),
            display_name: code.to_owned(),
            attribution: String::new(),
            terms_class: String::new(),
            terms_snapshot: String::new(),
            docs_url: String::new(),
            local_use_notice: String::new(),
            history_note: String::new(),
            asset_class: AssetClass::Crypto,
            exchange_type: ExchangeType::Centralized,
            rate_limit: String::new(),
            symbols: Vec::new(),
            supports_history: true,
            supports_live: true,
            supports_trades: true,
            trade_history_note: String::new(),
        }
    }

    fn typed_symbol(
        venue: &str,
        symbol: &str,
        display: &str,
        base: &str,
        quote: &str,
        description: &str,
        market_type: MarketType,
    ) -> CanonicalSymbol {
        CanonicalSymbol::new_with_metadata(
            venue,
            symbol,
            symbol,
            display,
            base,
            quote,
            description,
            market_type,
        )
        .expect("typed symbol")
    }

    fn multi_source_store() -> SymbolCatalogStore {
        let mut store = SymbolCatalogStore::from_venue_info(&[
            venue_info("BINANCE"),
            venue_info("BYBIT"),
            venue_info("DERIBIT"),
            venue_info("HYPERLIQUID"),
        ]);
        store.apply_cache(
            "BINANCE",
            vec![
                symbol("BINANCE", "BTCUSDT", "BTC/USDT", "BTC", "USDT"),
                symbol("BINANCE", "XAAAUSDT", "XAAA/USDT", "XAAA", "USDT"),
                symbol("BINANCE", "XDDDBTC", "XDDD/BTC", "XDDD", "BTC"),
                symbol("BINANCE", "WXAAAZUSDT", "WXAAAZ/USDT", "WXAAAZ", "USDT"),
            ],
            1_000,
        );
        store.apply_cache(
            "BYBIT",
            vec![
                symbol("BYBIT", "BTCUSDT", "BTC/USDT", "BTC", "USDT"),
                symbol("BYBIT", "XAAAUSDT", "XAAA/USDT", "XAAA", "USDT"),
            ],
            1_000,
        );
        store.apply_cache(
            "HYPERLIQUID",
            vec![
                typed_symbol(
                    "HYPERLIQUID",
                    "BTC",
                    "BTC",
                    "BTC",
                    "USD",
                    "BTC Perpetual",
                    MarketType::Perpetual,
                ),
                typed_symbol(
                    "HYPERLIQUID",
                    "ETH",
                    "ETH",
                    "ETH",
                    "USD",
                    "ETH Perpetual",
                    MarketType::Perpetual,
                ),
            ],
            1_000,
        );
        store.apply_cache(
            "DERIBIT",
            vec![
                typed_symbol(
                    "DERIBIT",
                    "BTC-PERPETUAL",
                    "BTC-PERPETUAL",
                    "BTC",
                    "USD",
                    "BTC Perpetual",
                    MarketType::Perpetual,
                ),
                typed_symbol(
                    "DERIBIT",
                    "BTC-27MAR26",
                    "BTC-27MAR26",
                    "BTC",
                    "",
                    "BTC 27MAR26 Future",
                    MarketType::Future,
                ),
            ],
            1_000,
        );
        store
    }

    #[test]
    fn search_all_ranks_exact_first_and_keeps_same_ticker_sources_separate() {
        let store = multi_source_store();
        assert_eq!(store.total_symbols(), 10);
        let rows = store.search_all("btcusdt", None, None);
        let labelled: Vec<(&str, &str)> =
            rows.iter().map(|row| (row.venue(), row.ticker())).collect();
        assert_eq!(labelled, vec![("BINANCE", "BTCUSDT"), ("BYBIT", "BTCUSDT")]);
        assert_eq!(rows[0].description(), "BTC / USDT");
        assert_eq!(rows[0].market_type(), MarketType::Spot);
        // Separators are ignored the same way as the single-venue ranking.
        for query in ["btc/usdt", "btc-usdt", " BTCUSDT "] {
            let rows = store.search_all(query, None, None);
            assert_eq!(rows[0].venue(), "BINANCE", "query {query}");
            assert_eq!(rows[0].ticker(), "BTCUSDT", "query {query}");
        }
        // Exact ticker rows rank before prefix rows, which rank before contains rows.
        let rows = store.search_all("xaaa", None, None);
        let tickers: Vec<&str> = rows.iter().map(CatalogRow::ticker).collect();
        assert_eq!(
            tickers,
            vec!["XAAAUSDT", "XAAAUSDT", "WXAAAZUSDT"],
            "exact base matches first, then contains"
        );
        assert_eq!(rows[0].venue(), "BINANCE");
        assert_eq!(rows[1].venue(), "BYBIT");
        let rows = store.search_all("xdddb", None, None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].ticker(), "XDDDBTC");
        // Empty query lists the full filtered catalog in venue then ticker order.
        let all = store.search_all("", None, None);
        assert_eq!(all.len(), 10);
        assert_eq!(
            all.iter()
                .map(|row| (row.venue(), row.ticker()))
                .collect::<Vec<_>>(),
            vec![
                ("BINANCE", "BTCUSDT"),
                ("BINANCE", "WXAAAZUSDT"),
                ("BINANCE", "XAAAUSDT"),
                ("BINANCE", "XDDDBTC"),
                ("BYBIT", "BTCUSDT"),
                ("BYBIT", "XAAAUSDT"),
                ("DERIBIT", "BTC-27MAR26"),
                ("DERIBIT", "BTC-PERPETUAL"),
                ("HYPERLIQUID", "BTC"),
                ("HYPERLIQUID", "ETH"),
            ]
        );
        // A separator-only query returns nothing.
        assert!(store.search_all("///", None, None).is_empty());
    }

    #[test]
    fn search_all_matches_descriptions_and_applies_source_and_market_filters() {
        let store = multi_source_store();
        let perpetual_rows = store.search_all("perpetual", None, None);
        assert_eq!(perpetual_rows.len(), 3);
        assert!(
            perpetual_rows
                .iter()
                .all(|row| row.market_type() == MarketType::Perpetual)
        );
        assert!(perpetual_rows.iter().any(|row| row.ticker() == "BTC"));
        assert!(
            perpetual_rows
                .iter()
                .any(|row| row.ticker() == "BTC-PERPETUAL")
        );
        assert_eq!(
            store.market_types_present(None),
            vec![MarketType::Spot, MarketType::Perpetual, MarketType::Future]
        );
        assert_eq!(
            store.market_types_present(Some("BINANCE")),
            vec![MarketType::Spot]
        );
        assert_eq!(
            store.market_types_present(Some("DERIBIT")),
            vec![MarketType::Perpetual, MarketType::Future]
        );
        // Source filter.
        let bybit = store.search_all("", Some("bybit"), None);
        assert_eq!(bybit.len(), 2);
        assert!(bybit.iter().all(|row| row.venue() == "BYBIT"));
        // Market filter.
        let futures = store.search_all("", None, Some(MarketType::Future));
        assert_eq!(futures.len(), 1);
        assert_eq!(futures[0].ticker(), "BTC-27MAR26");
        // Filters combine with a query.
        let combined = store.search_all("btc", Some("DERIBIT"), None);
        assert_eq!(
            combined.iter().map(|row| row.ticker()).collect::<Vec<_>>(),
            vec!["BTC-27MAR26", "BTC-PERPETUAL"]
        );
        let combined = store.search_all("btc", Some("DERIBIT"), Some(MarketType::Perpetual));
        assert_eq!(combined.len(), 1);
        assert_eq!(combined[0].ticker(), "BTC-PERPETUAL");
        // Empty-query filters.
        assert_eq!(
            store
                .search_all("", Some("HYPERLIQUID"), Some(MarketType::Perpetual))
                .len(),
            2
        );
        assert!(
            store
                .search_all("", Some("BINANCE"), Some(MarketType::Perpetual))
                .is_empty()
        );
    }

    #[test]
    fn revision_tracks_catalog_mutations() {
        let mut store = multi_source_store();
        let revision = store.revision();
        assert!(revision >= 4);
        store.begin_refresh("BINANCE");
        assert_ne!(store.revision(), revision);
        let revision = store.revision();
        store.apply_failed("BINANCE", String::from("HTTP status 503"));
        assert_ne!(store.revision(), revision);
        let revision = store.revision();
        store.apply_fetched("BINANCE", catalog(), 2_000, None);
        assert_ne!(store.revision(), revision);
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
            asset_class: AssetClass::Crypto,
            exchange_type: ExchangeType::Centralized,
            rate_limit: String::new(),
            symbols: vec![String::from("BTCUSDT")],
            supports_history: true,
            supports_live: true,
            supports_trades: true,
            trade_history_note: String::new(),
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
            asset_class: AssetClass::Crypto,
            exchange_type: ExchangeType::Centralized,
            rate_limit: String::new(),
            symbols: vec![String::from("BTCUSDT")],
            supports_history: true,
            supports_live: true,
            supports_trades: true,
            trade_history_note: String::new(),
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
            asset_class: AssetClass::Crypto,
            exchange_type: ExchangeType::Centralized,
            rate_limit: String::new(),
            symbols: vec![String::from("BTCUSDT"), String::from("ETHUSDT")],
            supports_history: true,
            supports_live: true,
            supports_trades: true,
            trade_history_note: String::new(),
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

    #[test]
    fn large_catalog_cache_round_trips_atomically() {
        struct NoAdapters;
        impl AdapterProvider for NoAdapters {
            fn adapter(
                &self,
                _venue: &str,
            ) -> Option<std::sync::Arc<dyn ochart_adapters::VenueAdapter>> {
                None
            }
        }
        let symbols: Vec<CanonicalSymbol> = (0..25_000)
            .map(|index| {
                let name = format!("SYM{index:05}USDT");
                symbol(
                    "BINANCE",
                    &name,
                    &format!("SYM{index:05}/USDT"),
                    &format!("SYM{index:05}"),
                    "USDT",
                )
            })
            .collect();
        let text = format_cache("BINANCE", &symbols, 1_798_272_415_000);
        assert!(text.len() as u64 <= MAX_CACHE_FILE_BYTES);
        assert!(symbols.len() <= MAX_CACHED_SYMBOLS);
        let dir = std::env::temp_dir().join(format!(
            "ochart-large-cache-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        save_cache_atomic(&dir, "BINANCE", &symbols, 1_798_272_415_000).expect("save large cache");
        let info = vec![VenueInfo {
            code: String::from("BINANCE"),
            display_name: String::from("Binance"),
            attribution: String::new(),
            terms_class: String::new(),
            terms_snapshot: String::new(),
            docs_url: String::new(),
            local_use_notice: String::new(),
            history_note: String::new(),
            asset_class: AssetClass::Crypto,
            exchange_type: ExchangeType::Centralized,
            rate_limit: String::new(),
            symbols: Vec::new(),
            supports_history: true,
            supports_live: true,
            supports_trades: true,
            trade_history_note: String::new(),
        }];
        let loaded = load_cached_catalogs(&dir, &NoAdapters, &info);
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].symbols.len(), 25_000);
        assert_eq!(loaded.entries[0].fetched_at_ms, 1_798_272_415_000);
        assert_eq!(loaded.entries[0].symbols[0].symbol(), "SYM00000USDT");
        assert_eq!(loaded.entries[0].symbols[24_999].symbol(), "SYM24999USDT");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_source_notices_isolate_one_venue() {
        let mut store = multi_source_store();
        store.apply_fetched("BYBIT", catalog(), 1_000, None);
        store.apply_fetched("DERIBIT", catalog(), 1_000, None);
        let total_before_failure = store.total_symbols();
        store.apply_failed("BINANCE", String::from("HTTP status 503\nbody details"));
        let notices = store.failed_source_notices();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(
            notices[0].starts_with("BINANCE: HTTP status 503"),
            "{notices:?}"
        );
        assert_eq!(
            *store.get("BYBIT").expect("bybit").status(),
            CatalogStatus::Ready
        );
        assert_eq!(
            *store.get("DERIBIT").expect("deribit").status(),
            CatalogStatus::Ready
        );
        assert_eq!(store.total_symbols(), total_before_failure);
    }
}
