//! Pure multi-source symbol search engine (no UI, IO or platform code).
//!
//! The shared record is [`CanonicalSymbol`] (one tradable instrument of one venue), the source
//! adapter interface is `ochart_adapters::VenueAdapter` (one implementation per venue) and the
//! search entry point is [`search_symbols`] over a [`SymbolCatalogStore`]. [`group_hits`]
//! collapses duplicate tickers across sources for presentation by the popup view.
//!
//! Query syntax and matching are defined by [`parse_query`] and [`MatchTier`]; the available
//! filter values come strictly from the loaded catalogs via the `available_*` functions so the
//! popup never offers a value the data does not support.

use std::collections::{BTreeSet, HashSet};

pub use ochart_adapters::{AssetClass, CanonicalSymbol, ExchangeType, MarketType};

use crate::symbol_catalog::{SymbolCatalogStore, VenueCatalog};

/// Parsed user query: an optional `source:` prefix plus remaining search words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedQuery {
    /// Canonical venue code requested by a `binance:`-style prefix, when recognised.
    pub source: Option<String>,
    /// Lowercased words to match (all words must match; separators are ignored).
    pub words: Vec<String>,
}

/// Active popup filters. `None` means "all" (and an empty list of available values hides the
/// filter or offers only "All sources" etc.).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchFilters {
    /// Asset class category (`Crypto`), when selected.
    pub category: Option<AssetClass>,
    /// Canonical venue code, when selected.
    pub source: Option<String>,
    /// Market type (spot, perpetual or future), when selected.
    pub market_type: Option<MarketType>,
    /// Venue exchange type (CEX or DEX), when selected.
    pub exchange_type: Option<ExchangeType>,
}

/// Rank tier of one match, in descending relevance order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MatchTier {
    /// Exact symbol, display pair, base/quote or description match.
    Exact = 0,
    /// Symbol (or display pair) starts with the query.
    SymbolPrefix = 1,
    /// Symbol contains the query as a substring.
    SymbolSubstring = 2,
    /// Description, base asset or name matches the query.
    Name = 3,
    /// Bounded typo-tolerant match (edit distance 1-2).
    Typo = 4,
}

/// One ranked hit from one source, with byte ranges for bold highlight rendering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    /// Canonical venue code.
    pub venue: String,
    /// Canonical instrument record.
    pub symbol: CanonicalSymbol,
    /// Rank tier.
    pub tier: MatchTier,
    /// Lower-is-better secondary score within a tier.
    pub score: u32,
    /// Byte ranges in [`CanonicalSymbol::symbol`] to render in bold.
    pub symbol_highlights: Vec<(usize, usize)>,
    /// Byte ranges in [`CanonicalSymbol::description`] to render in bold.
    pub description_highlights: Vec<(usize, usize)>,
}

/// One presentation row: either a single hit or a group of same-ticker hits across sources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchRow {
    /// A single ungrouped hit (boxed to keep the enum compact alongside groups).
    Hit(Box<SearchHit>),
    /// Several hits sharing a canonical ticker, collapsed unless `expanded`.
    Group {
        /// Shared ticker shown in the group header.
        ticker: String,
        /// Hits in deterministic venue order.
        hits: Vec<SearchHit>,
        /// Whether the popup currently shows every hit in this group.
        expanded: bool,
    },
}

impl SearchRow {
    /// Ticker shown for this row.
    pub fn ticker(&self) -> &str {
        match self {
            Self::Hit(hit) => hit.symbol.symbol(),
            Self::Group { ticker, .. } => ticker,
        }
    }

    /// First hit represented by this row (used when activating a collapsed group).
    pub fn primary_hit(&self) -> Option<&SearchHit> {
        match self {
            Self::Hit(hit) => Some(hit.as_ref()),
            Self::Group { hits, .. } => hits.first(),
        }
    }

    /// Number of source hits represented by this row.
    pub fn len(&self) -> usize {
        match self {
            Self::Hit(_) => 1,
            Self::Group { hits, .. } => hits.len(),
        }
    }

    /// Whether this row represents no hits (always false).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Compacts `text` (lowercase, separators removed) and records each compacted character's
/// starting byte offset in `text`, so match ranges map back to original byte offsets for bold
/// highlighting.
fn compact_with_map(text: &str) -> (String, Vec<usize>) {
    let mut compact = String::new();
    let mut map = Vec::new();
    for (offset, character) in text.char_indices() {
        if matches!(character, '/' | '-' | '_' | ' ' | '.' | ':') {
            continue;
        }
        for lower in character.to_lowercase() {
            compact.push(lower);
            map.push(offset);
        }
    }
    (compact, map)
}

/// Removes case and separator differences (`/`, `-`, `_`, spaces) from `text`.
pub fn compact_key(text: &str) -> String {
    compact_with_map(text).0
}

/// Maps compacted character ranges back to byte ranges in the original `text`.
fn map_ranges(ranges: &[(usize, usize)], map: &[usize], original: &str) -> Vec<(usize, usize)> {
    ranges
        .iter()
        .filter_map(|&(start, end)| {
            let mapped_start = *map.get(start)?;
            let mapped_end = map
                .get(end.saturating_sub(1))
                .map_or(original.len(), |&offset| {
                    original[offset..]
                        .chars()
                        .next()
                        .map_or(original.len(), |character| offset + character.len_utf8())
                });
            (mapped_start < mapped_end).then_some((mapped_start, mapped_end))
        })
        .collect()
}

/// Parses a query into an optional `source:` prefix and search words.
///
/// A prefix is recognised only when its name matches a venue in `catalog` (case-insensitive),
/// so ordinary tickers containing a colon are never mis-parsed. Every remaining word is
/// lowercased and compacted; multiple words narrow the result set.
pub fn parse_query(catalog: &SymbolCatalogStore, query: &str) -> ParsedQuery {
    let trimmed = query.trim();
    let mut source = None;
    let mut rest = trimmed;
    if let Some((prefix, tail)) = trimmed.split_once(':') {
        let venues = catalog.venues();
        if let Some(venue) = venues
            .iter()
            .find(|venue| venue.eq_ignore_ascii_case(prefix.trim()))
        {
            source = Some(venue.clone());
            rest = tail;
        }
    }
    let words = rest
        .split_whitespace()
        .map(compact_key)
        .filter(|word| !word.is_empty())
        .collect();
    ParsedQuery { source, words }
}

/// Whether one catalog entry satisfies the non-query filters.
fn filter_allows(entry: &VenueCatalog, filters: &SearchFilters) -> bool {
    filters
        .category
        .is_none_or(|category| entry.asset_class() == category)
        && filters
            .exchange_type
            .is_none_or(|kind| entry.exchange_type() == kind)
}

/// Ranked hits across all catalogs for `query` and `filters`.
///
/// Every word of the parsed query must match; source prefix in the query overrides the source
/// filter. Tiers order exact symbol matches first, then symbol prefixes, symbol substrings,
/// name/description matches and finally typo-tolerant matches. Ties break deterministically by
/// score, ticker length, ticker, venue code.
pub fn search_symbols(
    catalog: &SymbolCatalogStore,
    query: &str,
    filters: &SearchFilters,
) -> Vec<SearchHit> {
    let parsed = parse_query(catalog, query);
    let source = parsed.source.as_deref().or(filters.source.as_deref());
    let mut hits = Vec::new();
    for venue in catalog.venues() {
        if source.is_some_and(|filter| !venue.eq_ignore_ascii_case(filter.trim())) {
            continue;
        }
        let Some(entry) = catalog.get(&venue) else {
            continue;
        };
        if !filter_allows(entry, filters) {
            continue;
        }
        for symbol in entry.symbols() {
            if filters
                .market_type
                .is_some_and(|kind| symbol.market_type() != kind)
            {
                continue;
            }
            if let Some(rank) = rank_symbol(symbol, &parsed.words) {
                hits.push(SearchHit {
                    venue: venue.clone(),
                    symbol: symbol.clone(),
                    tier: rank.tier,
                    score: rank.score,
                    symbol_highlights: rank.symbol_highlights,
                    description_highlights: rank.description_highlights,
                });
            }
        }
    }
    hits.sort_by(|left, right| {
        left.tier
            .cmp(&right.tier)
            .then_with(|| left.score.cmp(&right.score))
            .then_with(|| left.symbol.symbol().len().cmp(&right.symbol.symbol().len()))
            .then_with(|| left.symbol.symbol().cmp(right.symbol.symbol()))
            .then_with(|| left.venue.cmp(&right.venue))
    });
    hits
}

/// Ranking data for one matched symbol.
struct SymbolRank {
    tier: MatchTier,
    score: u32,
    symbol_highlights: Vec<(usize, usize)>,
    description_highlights: Vec<(usize, usize)>,
}

/// Evaluates all words against one symbol, returning the worst (highest numeric) tier.
fn rank_symbol(symbol: &CanonicalSymbol, words: &[String]) -> Option<SymbolRank> {
    if words.is_empty() {
        return Some(SymbolRank {
            tier: MatchTier::SymbolPrefix,
            score: 0,
            symbol_highlights: Vec::new(),
            description_highlights: Vec::new(),
        });
    }
    let (sym, sym_map) = compact_with_map(symbol.symbol());
    let (description, description_map) = compact_with_map(symbol.description());
    let display = compact_key(symbol.display_name());
    let base = compact_key(symbol.base());
    let quote = compact_key(symbol.quote());
    let mut worst = MatchTier::Exact;
    let mut score = 0u32;
    let mut symbol_matches = Vec::new();
    let mut description_matches = Vec::new();
    for word in words {
        let tier = if sym == *word
            || display == *word
            || base == *word
            || quote == *word
            || description == *word
        {
            MatchTier::Exact
        } else if sym.starts_with(word) || display.starts_with(word) {
            MatchTier::SymbolPrefix
        } else if sym.contains(word) || display.contains(word) {
            MatchTier::SymbolSubstring
        } else if description.contains(word) || base.contains(word) || quote.contains(word) {
            MatchTier::Name
        } else {
            return None;
        };
        if tier > worst {
            worst = tier;
        }
        score = score.saturating_add(symbol.symbol().len() as u32);
        if let Some(position) = sym.find(word) {
            symbol_matches.push((position, position + word.len()));
        } else if let Some(position) = description.find(word) {
            description_matches.push((position, position + word.len()));
        }
    }
    symbol_matches.sort_unstable();
    symbol_matches.dedup();
    description_matches.sort_unstable();
    description_matches.dedup();
    Some(SymbolRank {
        tier: worst,
        score,
        symbol_highlights: map_ranges(&symbol_matches, &sym_map, symbol.symbol()),
        description_highlights: map_ranges(
            &description_matches,
            &description_map,
            symbol.description(),
        ),
    })
}

/// Groups consecutive hits with the same ticker into one collapsed/expanded group row.
///
/// A group is created only when the same ticker appears on more than one source; single hits
/// remain plain [`SearchRow::Hit`] rows. `expanded` holds tickers currently expanded by the
/// user.
pub fn group_hits(hits: Vec<SearchHit>, expanded: &BTreeSet<String>) -> Vec<SearchRow> {
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for hit in &hits {
        *counts.entry(hit.symbol.symbol()).or_default() += 1;
    }
    let mut seen = BTreeSet::new();
    let mut rows: Vec<SearchRow> = Vec::new();
    for (index, hit) in hits.iter().enumerate() {
        let ticker = hit.symbol.symbol();
        if !seen.insert(ticker) {
            continue;
        }
        if counts.get(ticker).copied().unwrap_or(0) <= 1 {
            rows.push(SearchRow::Hit(Box::new(hit.clone())));
        } else {
            let group: Vec<SearchHit> = hits[index..]
                .iter()
                .filter(|candidate| candidate.symbol.symbol() == ticker)
                .cloned()
                .collect();
            rows.push(SearchRow::Group {
                ticker: ticker.to_owned(),
                hits: group,
                expanded: expanded.contains(ticker),
            });
        }
    }
    rows
}

/// Categories present in the loaded catalogs, in fixed display order.
pub fn available_categories(catalog: &SymbolCatalogStore) -> Vec<AssetClass> {
    let mut present = HashSet::new();
    for venue in catalog.venues() {
        if let Some(entry) = catalog.get(&venue)
            && entry.symbol_count() > 0
        {
            present.insert(entry.asset_class());
        }
    }
    [AssetClass::Crypto]
        .into_iter()
        .filter(|category| present.contains(category))
        .collect()
}

/// Venue codes present in the loaded catalogs (sorted, with at least one symbol).
pub fn available_sources(catalog: &SymbolCatalogStore) -> Vec<String> {
    catalog
        .venues()
        .into_iter()
        .filter(|venue| {
            catalog
                .get(venue)
                .is_some_and(|entry| entry.symbol_count() > 0)
        })
        .collect()
}

/// Market types present across the loaded catalogs (or one source), in fixed display order.
pub fn available_market_types(
    catalog: &SymbolCatalogStore,
    source: Option<&str>,
) -> Vec<MarketType> {
    let mut present = [false; 3];
    for venue in catalog.venues() {
        if source.is_some_and(|filter| !venue.eq_ignore_ascii_case(filter.trim())) {
            continue;
        }
        let Some(entry) = catalog.get(&venue) else {
            continue;
        };
        for symbol in entry.symbols() {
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

/// Exchange types present across the loaded catalogs (or one source), in fixed display order.
pub fn available_exchange_types(
    catalog: &SymbolCatalogStore,
    source: Option<&str>,
) -> Vec<ExchangeType> {
    let mut present = [false; 2];
    for venue in catalog.venues() {
        if source.is_some_and(|filter| !venue.eq_ignore_ascii_case(filter.trim())) {
            continue;
        }
        if let Some(entry) = catalog.get(&venue)
            && entry.symbol_count() > 0
        {
            present[match entry.exchange_type() {
                ExchangeType::Centralized => 0,
                ExchangeType::Decentralized => 1,
            }] = true;
        }
    }
    [ExchangeType::Centralized, ExchangeType::Decentralized]
        .into_iter()
        .zip(present)
        .filter_map(|(kind, seen)| seen.then_some(kind))
        .collect()
}

/// Short notices for sources whose background refresh failed, without blocking other sources.
pub fn failed_source_notices(catalog: &SymbolCatalogStore) -> Vec<String> {
    catalog.failed_source_notices()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::VenueInfo;

    fn venue(code: &str, exchange_type: ExchangeType) -> VenueInfo {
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
            exchange_type,
            rate_limit: String::new(),
            symbols: Vec::new(),
            supports_history: true,
            supports_live: true,
            supports_trades: true,
            trade_history_note: String::new(),
        }
    }

    fn symbol(venue: &str, symbol: &str, description: &str, market: MarketType) -> CanonicalSymbol {
        CanonicalSymbol::new_with_metadata(
            venue,
            symbol,
            symbol,
            symbol,
            symbol,
            "USD",
            description,
            market,
        )
        .expect("valid symbol")
    }

    fn store() -> SymbolCatalogStore {
        let info = vec![
            venue("BINANCE", ExchangeType::Centralized),
            venue("COINBASE", ExchangeType::Centralized),
            venue("HYPERLIQUID", ExchangeType::Decentralized),
        ];
        let mut store = SymbolCatalogStore::from_venue_info(&info);
        store.apply_cache(
            "BINANCE",
            vec![
                symbol("BINANCE", "BTCUSDT", "Bitcoin / USDT", MarketType::Spot),
                symbol("BINANCE", "BTC-USDT", "Bitcoin / USDT", MarketType::Spot),
                symbol("BINANCE", "BTC/USDT", "Bitcoin / USDT", MarketType::Spot),
                symbol("BINANCE", "ETHUSDT", "Ether / USDT", MarketType::Spot),
                symbol(
                    "BINANCE",
                    "BTC-PERP",
                    "Bitcoin Perpetual",
                    MarketType::Perpetual,
                ),
            ],
            1,
        );
        store.apply_cache(
            "COINBASE",
            vec![
                symbol(
                    "COINBASE",
                    "BTC-USD",
                    "Bitcoin / U.S. Dollar",
                    MarketType::Spot,
                ),
                symbol("COINBASE", "BTCUSDT", "Bitcoin / USDT", MarketType::Spot),
            ],
            1,
        );
        store.apply_cache(
            "HYPERLIQUID",
            vec![symbol(
                "HYPERLIQUID",
                "BTC",
                "Bitcoin Perpetual",
                MarketType::Perpetual,
            )],
            1,
        );
        store
    }

    #[test]
    fn parse_query_recognises_source_prefix_and_words() {
        let catalog = store();
        let parsed = parse_query(&catalog, "  BiNaNcE : btc/usdt  bitcoin usd ");
        assert_eq!(parsed.source.as_deref(), Some("BINANCE"));
        assert_eq!(parsed.words, vec!["btcusdt", "bitcoin", "usd"]);
        let plain = parse_query(&catalog, "btc-usdt");
        assert_eq!(plain.source, None);
        assert_eq!(plain.words, vec!["btcusdt"]);
        let unknown = parse_query(&catalog, "unknown:btc");
        assert_eq!(unknown.source, None);
        assert_eq!(unknown.words, vec!["unknownbtc"]);
    }

    #[test]
    fn highlights_map_to_original_symbol_and_description_bytes() {
        let catalog = store();
        let filters = SearchFilters {
            source: Some("BINANCE".to_owned()),
            ..SearchFilters::default()
        };
        let hits = search_symbols(&catalog, "btc/usdt", &filters);
        let hit = hits
            .iter()
            .find(|hit| hit.symbol.symbol() == "BTC-USDT")
            .expect("separated symbol matches");
        assert_eq!(hit.tier, MatchTier::Exact);
        assert_eq!(hit.symbol_highlights, vec![(0, 8)]);
        assert_eq!(&hit.symbol.symbol()[0..8], "BTC-USDT");

        let usdt = search_symbols(&catalog, "usdt", &filters);
        let hit = usdt
            .iter()
            .find(|hit| hit.symbol.symbol() == "BTC/USDT")
            .expect("btc/usdt matches");
        assert_eq!(hit.symbol_highlights, vec![(4, 8)]);
        assert_eq!(&hit.symbol.symbol()[4..8], "USDT");
    }

    #[test]
    fn multi_word_and_source_prefix_narrow_results() {
        let catalog = store();
        let hits = search_symbols(&catalog, "bitcoin usd", &SearchFilters::default());
        assert!(!hits.is_empty());
        assert!(hits.iter().all(|hit| {
            let fields = [
                compact_key(hit.symbol.symbol()),
                compact_key(hit.symbol.display_name()),
                compact_key(hit.symbol.description()),
                compact_key(hit.symbol.base()),
                compact_key(hit.symbol.quote()),
            ];
            fields.iter().any(|field| field.contains("bitcoin"))
                && fields.iter().any(|field| field.contains("usd"))
        }));
        assert!(hits.iter().any(|hit| hit.venue == "COINBASE"));
        let prefix = search_symbols(&catalog, "binance:btc", &SearchFilters::default());
        assert!(!prefix.is_empty());
        assert!(prefix.iter().all(|hit| hit.venue == "BINANCE"));
    }

    #[test]
    fn ranking_orders_exact_then_prefix_then_substring_then_name() {
        let catalog = store();
        let hits = search_symbols(&catalog, "btc", &SearchFilters::default());
        assert_eq!(hits.first().expect("hit").tier, MatchTier::Exact);
        for pair in hits.windows(2) {
            assert!(pair[0].tier <= pair[1].tier, "tiers must be ordered");
        }
        let name = search_symbols(&catalog, "dollar", &SearchFilters::default());
        assert!(name.iter().any(|hit| hit.tier == MatchTier::Name));
    }

    #[test]
    fn filters_expose_only_loaded_values() {
        let catalog = store();
        assert_eq!(available_categories(&catalog), vec![AssetClass::Crypto]);
        assert_eq!(
            available_sources(&catalog),
            vec!["BINANCE", "COINBASE", "HYPERLIQUID"]
        );
        assert_eq!(
            available_market_types(&catalog, None),
            vec![MarketType::Spot, MarketType::Perpetual]
        );
        assert_eq!(
            available_market_types(&catalog, Some("COINBASE")),
            vec![MarketType::Spot]
        );
        assert_eq!(
            available_exchange_types(&catalog, None),
            vec![ExchangeType::Centralized, ExchangeType::Decentralized]
        );
        let filtered = search_symbols(
            &catalog,
            "btc",
            &SearchFilters {
                exchange_type: Some(ExchangeType::Decentralized),
                ..SearchFilters::default()
            },
        );
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].venue, "HYPERLIQUID");
    }

    #[test]
    fn group_hits_collapses_same_ticker_across_sources() {
        let catalog = store();
        let hits = search_symbols(&catalog, "btcusdt", &SearchFilters::default());
        let collapsed = group_hits(hits.clone(), &BTreeSet::new());
        assert!(collapsed.iter().any(|row| matches!(
            row,
            SearchRow::Group { ticker, hits, expanded: false }
                if ticker == "BTCUSDT" && hits.len() == 2
        )));
        let expanded = group_hits(hits, &BTreeSet::from(["BTCUSDT".to_owned()]));
        assert!(expanded.iter().any(|row| matches!(
            row,
            SearchRow::Group { ticker, hits, expanded: true, .. }
                if ticker == "BTCUSDT" && hits.len() == 2
        )));
    }

    #[test]
    fn failed_source_notices_are_short_and_isolated() {
        let mut catalog = store();
        catalog.apply_failed("COINBASE", "HTTP 503: service unavailable".to_owned());
        let notices = failed_source_notices(&catalog);
        assert_eq!(notices.len(), 1);
        assert!(notices[0].starts_with("COINBASE: HTTP 503"));
        assert!(!search_symbols(&catalog, "btc", &SearchFilters::default()).is_empty());
    }
}
