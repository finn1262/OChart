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

use std::collections::{BTreeMap, BTreeSet, HashSet};

pub use ochart_adapters::{AssetClass, CanonicalSymbol, ExchangeType, MarketType};

use crate::symbol_catalog::{SymbolCatalogStore, VenueCatalog};

/// Maximum compacted length considered for bounded typo matching (also caps DP stack arrays).
const MAX_TYPO_LEN: usize = 128;
/// Maximum Damerau-Levenshtein edit distance accepted for a typo match.
const TYPO_MAX_DISTANCE: usize = 2;
/// Minimum compacted word length eligible for typo matching (short queries stay exact).
const TYPO_MIN_WORD_CHARS: usize = 3;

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

/// Separators ignored when comparing symbols, display pairs and descriptions.
const fn is_separator(character: char) -> bool {
    matches!(character, '/' | '-' | '_' | ' ' | '.' | ':')
}

/// Compacts `text` (lowercase, separators removed) into reusable buffers and records each
/// compacted character's starting byte offset in `text`, so match ranges map back to original
/// byte offsets for bold highlighting.
fn compact_into(text: &str, compact: &mut String, map: &mut Vec<usize>) {
    compact.clear();
    map.clear();
    if text.is_ascii() {
        for (offset, &byte) in text.as_bytes().iter().enumerate() {
            if is_ascii_separator(byte) {
                continue;
            }
            compact.push(byte.to_ascii_lowercase() as char);
            map.push(offset);
        }
        return;
    }
    for (offset, character) in text.char_indices() {
        if is_separator(character) {
            continue;
        }
        for lower in character.to_lowercase() {
            // One map entry per compact byte: compact byte offsets index directly into `map`.
            map.resize(map.len() + lower.len_utf8(), offset);
            compact.push(lower);
        }
    }
}

/// Compacts `text` into a reusable buffer without recording a byte-offset map.
fn compact_into_plain(text: &str, compact: &mut String) {
    compact.clear();
    if text.is_ascii() {
        for &byte in text.as_bytes() {
            if !is_ascii_separator(byte) {
                compact.push(byte.to_ascii_lowercase() as char);
            }
        }
        return;
    }
    for character in text.chars() {
        if !is_separator(character) {
            compact.extend(character.to_lowercase());
        }
    }
}

const fn is_ascii_separator(byte: u8) -> bool {
    matches!(byte, b'/' | b'-' | b'_' | b' ' | b'.' | b':')
}

/// Compacts `text` (lowercase, separators removed) and records each compacted character's
/// starting byte offset in `text`, so match ranges map back to original byte offsets for bold
/// highlighting.
fn compact_with_map(text: &str) -> (String, Vec<usize>) {
    let mut compact = String::new();
    let mut map = Vec::new();
    compact_into(text, &mut compact, &mut map);
    (compact, map)
}

/// Removes case and separator differences (`/`, `-`, `_`, spaces, `.`, `:`) from `text`.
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

/// Sorts and merges overlapping or adjacent compacted-byte ranges.
fn merge_ranges(ranges: &mut Vec<(usize, usize)>) {
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges.drain(..) {
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }
    *ranges = merged;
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

/// Reusable compacted fields and byte maps for one symbol, amortising allocations across a
/// whole catalog scan.
struct RankScratch {
    sym: String,
    sym_map: Vec<usize>,
    display: String,
    base: String,
    quote: String,
    description: String,
    description_map: Vec<usize>,
    /// Whether the display label equals the canonical ticker (reuses `sym`).
    display_same: bool,
    /// Reusable buffer for one compacted description token during typo matching.
    token: String,
    /// Reusable byte-frequency counts for the typo prefilter.
    counts: [u16; 128],
}

impl RankScratch {
    fn new() -> Self {
        Self {
            sym: String::new(),
            sym_map: Vec::new(),
            display: String::new(),
            display_same: false,
            base: String::new(),
            quote: String::new(),
            description: String::new(),
            description_map: Vec::new(),
            token: String::new(),
            counts: [0; 128],
        }
    }

    /// Compacts only fields whose raw byte length can still match the shortest query word
    /// (compaction removes separators, so compact length never exceeds raw byte length).
    fn reset(&mut self, symbol: &CanonicalSymbol, min_field_bytes: usize) {
        compact_into(symbol.symbol(), &mut self.sym, &mut self.sym_map);
        self.display_same = symbol.display_name() == symbol.symbol();
        if !self.display_same {
            if symbol.display_name().len() >= min_field_bytes {
                compact_into_plain(symbol.display_name(), &mut self.display);
            } else {
                self.display.clear();
            }
        }
        if symbol.base().len() >= min_field_bytes {
            compact_into_plain(symbol.base(), &mut self.base);
        } else {
            self.base.clear();
        }
        if symbol.quote().len() >= min_field_bytes {
            compact_into_plain(symbol.quote(), &mut self.quote);
        } else {
            self.quote.clear();
        }
        if symbol.description().len() >= min_field_bytes {
            compact_into(
                symbol.description(),
                &mut self.description,
                &mut self.description_map,
            );
        } else {
            self.description.clear();
            self.description_map.clear();
        }
    }
}

/// Ranked hits across all catalogs for `query` and `filters`.
///
/// Every word of the parsed query must match; the `source:` prefix in the query overrides the
/// source filter. Tiers order exact symbol matches first, then symbol prefixes, symbol
/// substrings, name/description matches and finally typo-tolerant matches. Ties break
/// deterministically by score, ticker length, ticker, venue code. An empty query returns every
/// row allowed by the filters in catalog order.
pub fn search_symbols(
    catalog: &SymbolCatalogStore,
    query: &str,
    filters: &SearchFilters,
) -> Vec<SearchHit> {
    let parsed = parse_query(catalog, query);
    let source = parsed
        .source
        .as_deref()
        .or(filters.source.as_deref())
        .map(str::trim)
        .filter(|code| !code.is_empty());
    let typo_contexts: Vec<WordTypoContext<'_>> = parsed
        .words
        .iter()
        .map(|word| WordTypoContext::new(word))
        .collect();
    let min_field_bytes = parsed
        .words
        .iter()
        .map(|word| word.chars().count().saturating_sub(TYPO_MAX_DISTANCE))
        .min()
        .unwrap_or(0);
    let mut hits = Vec::new();
    let mut scratch = RankScratch::new();
    for venue in catalog.venues() {
        if source.is_some_and(|filter| !venue.eq_ignore_ascii_case(filter)) {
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
            scratch.reset(symbol, min_field_bytes);
            let rank = if parsed.words.is_empty() {
                Some(SymbolRank {
                    tier: MatchTier::Exact,
                    score: 0,
                    symbol_highlights: Vec::new(),
                    description_highlights: Vec::new(),
                })
            } else {
                rank_symbol(symbol, &mut scratch, &parsed.words, &typo_contexts)
            };
            if let Some(rank) = rank {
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
    if !parsed.words.is_empty() {
        hits.sort_by(|left, right| {
            left.tier
                .cmp(&right.tier)
                .then_with(|| left.score.cmp(&right.score))
                .then_with(|| left.symbol.symbol().len().cmp(&right.symbol.symbol().len()))
                .then_with(|| left.symbol.symbol().cmp(right.symbol.symbol()))
                .then_with(|| left.venue.cmp(&right.venue))
        });
    }
    hits
}

/// Ranking data for one matched symbol.
struct SymbolRank {
    tier: MatchTier,
    score: u32,
    symbol_highlights: Vec<(usize, usize)>,
    description_highlights: Vec<(usize, usize)>,
}

/// Ranking data for one query word against one symbol; compact ranges map to original bytes.
struct WordRank {
    tier: MatchTier,
    penalty: u32,
    symbol_range: Option<(usize, usize)>,
    description_range: Option<(usize, usize)>,
}

/// Evaluates all words against one symbol, returning the worst (highest numeric) tier.
fn rank_symbol(
    symbol: &CanonicalSymbol,
    scratch: &mut RankScratch,
    words: &[String],
    typo_contexts: &[WordTypoContext<'_>],
) -> Option<SymbolRank> {
    let mut worst = MatchTier::Exact;
    let mut score = 0u32;
    let mut symbol_ranges = Vec::new();
    let mut description_ranges = Vec::new();
    for (word, typo_context) in words.iter().zip(typo_contexts) {
        let rank = match_word(symbol, word, typo_context, scratch)?;
        worst = worst.max(rank.tier);
        score = score.saturating_add(rank.penalty);
        if let Some(range) = rank.symbol_range {
            symbol_ranges.push(range);
        }
        if let Some(range) = rank.description_range {
            description_ranges.push(range);
        }
    }
    merge_ranges(&mut symbol_ranges);
    merge_ranges(&mut description_ranges);
    Some(SymbolRank {
        tier: worst,
        score,
        symbol_highlights: map_ranges(&symbol_ranges, &scratch.sym_map, symbol.symbol()),
        description_highlights: map_ranges(
            &description_ranges,
            &scratch.description_map,
            symbol.description(),
        ),
    })
}

/// Matches one compacted word against the compacted fields of one symbol.
fn match_word(
    symbol: &CanonicalSymbol,
    word: &str,
    typo_context: &WordTypoContext<'_>,
    scratch: &mut RankScratch,
) -> Option<WordRank> {
    if let Some(rank) = strict_word_rank(
        word,
        &scratch.sym,
        if scratch.display_same {
            &scratch.sym
        } else {
            &scratch.display
        },
        &scratch.base,
        &scratch.quote,
        &scratch.description,
    ) {
        return Some(rank);
    }
    best_typo(symbol, typo_context, scratch)
}

/// Strict (non-typo) match of one word, returning its tier, penalty and highlight ranges.
fn strict_word_rank(
    word: &str,
    sym: &str,
    display: &str,
    base: &str,
    quote: &str,
    description: &str,
) -> Option<WordRank> {
    let (tier, penalty) = if sym == word {
        (MatchTier::Exact, 0)
    } else if display == word {
        (MatchTier::Exact, 1)
    } else if base == word {
        (MatchTier::Exact, 2)
    } else if quote == word {
        (MatchTier::Exact, 3)
    } else if description == word {
        (MatchTier::Exact, 4)
    } else if sym.starts_with(word) {
        (MatchTier::SymbolPrefix, 10)
    } else if display.starts_with(word) {
        (MatchTier::SymbolPrefix, 11)
    } else if let Some(position) = sym.find(word) {
        (
            MatchTier::SymbolSubstring,
            100 + position.min(u32::MAX as usize) as u32,
        )
    } else if let Some(position) = display.find(word) {
        (
            MatchTier::SymbolSubstring,
            101 + position.min(u32::MAX as usize) as u32,
        )
    } else if let Some(position) = description.find(word) {
        (
            MatchTier::Name,
            1_000 + position.min(u32::MAX as usize) as u32,
        )
    } else if let Some(position) = base.find(word) {
        (
            MatchTier::Name,
            1_001 + position.min(u32::MAX as usize) as u32,
        )
    } else {
        let position = quote.find(word)?;
        (
            MatchTier::Name,
            1_002 + position.min(u32::MAX as usize) as u32,
        )
    };
    let symbol_range = sym
        .find(word)
        .map(|position| (position, position + word.len()));
    let description_range = description
        .find(word)
        .map(|position| (position, position + word.len()));
    Some(WordRank {
        tier,
        penalty,
        symbol_range,
        description_range,
    })
}

/// Precomputed typo parameters for one compacted query word.
struct WordTypoContext<'a> {
    word: &'a str,
    /// Maximum edit distance allowed for this word length (zero disables typo matching).
    max: usize,
    /// Distinct ASCII byte counts in `word`, computed once per query word.
    ascii_counts: Vec<(u8, u16)>,
}

impl<'a> WordTypoContext<'a> {
    fn new(word: &'a str) -> Self {
        let word_chars = word.chars().count();
        let max = if !(TYPO_MIN_WORD_CHARS..=MAX_TYPO_LEN).contains(&word_chars) {
            0
        } else if word_chars < 5 {
            1
        } else {
            TYPO_MAX_DISTANCE
        };
        let mut ascii_counts: Vec<(u8, u16)> = Vec::new();
        if word.is_ascii() {
            for &byte in word.as_bytes() {
                if let Some(entry) = ascii_counts.iter_mut().find(|(key, _)| *key == byte) {
                    entry.1 += 1;
                } else {
                    ascii_counts.push((byte, 1));
                }
            }
        }
        Self {
            word,
            max,
            ascii_counts,
        }
    }

    fn is_eligible(&self) -> bool {
        self.max > 0
    }

    /// Cheap necessary condition before running the DP: edit distance is bounded below by both
    /// the unmatched word characters and the surplus candidate characters, so a multiset
    /// mismatch of more than `max` on either side cannot be within `max` edits.
    fn plausible(&self, candidate: &str, counts: &mut [u16; 128]) -> bool {
        if self.word.is_ascii() && candidate.is_ascii() {
            if self.word.len().abs_diff(candidate.len()) > self.max {
                return false;
            }
            counts.fill(0);
            for &byte in candidate.as_bytes() {
                counts[byte as usize] += 1;
            }
            let mut matched = 0usize;
            let mut missing = 0usize;
            for &(byte, count) in &self.ascii_counts {
                let common = (count as usize).min(counts[byte as usize] as usize);
                matched += common;
                missing += (count as usize) - common;
                if missing > self.max {
                    return false;
                }
            }
            return (candidate.len() - matched) <= self.max;
        }
        let word_chars: Vec<char> = self.word.chars().collect();
        let candidate_chars: Vec<char> = candidate.chars().collect();
        word_chars.len().abs_diff(candidate_chars.len()) <= self.max
            && word_chars
                .iter()
                .filter(|character| !candidate_chars.contains(character))
                .count()
                <= self.max
    }

    /// Bounded Damerau-Levenshtein distance, or `None` when it exceeds `self.max`.
    fn distance(&self, candidate: &str, counts: &mut [u16; 128]) -> Option<u32> {
        if !self.plausible(candidate, counts) {
            return None;
        }
        if self.word.is_ascii() && candidate.is_ascii() {
            return damerau_bounded(self.word.as_bytes(), candidate.as_bytes(), self.max);
        }
        let word_chars: Vec<char> = self.word.chars().collect();
        let candidate_chars: Vec<char> = candidate.chars().collect();
        damerau_bounded(&word_chars, &candidate_chars, self.max)
    }
}

/// Bounded optimal-string-alignment Damerau-Levenshtein distance (insert, delete, substitute,
/// adjacent transposition), returning `None` when the distance exceeds `max`.
fn damerau_bounded<T: Copy + PartialEq>(a: &[T], b: &[T], max: usize) -> Option<u32> {
    let m = a.len();
    let n = b.len();
    if m.abs_diff(n) > max || m > MAX_TYPO_LEN || n > MAX_TYPO_LEN {
        return None;
    }
    let inf = (max as u32) + 1;
    let mut prev2 = [inf; MAX_TYPO_LEN + 3];
    let mut prev1 = [inf; MAX_TYPO_LEN + 3];
    let mut curr = [inf; MAX_TYPO_LEN + 3];
    for (j, slot) in prev1.iter_mut().enumerate().take(n.min(max) + 1) {
        *slot = j as u32;
    }
    for i in 1..=m {
        curr.fill(inf);
        curr[0] = if i <= max { i as u32 } else { inf };
        let j_start = i.saturating_sub(max).max(1);
        let j_end = n.min(i + max);
        for j in j_start..=j_end {
            let cost = u32::from(a[i - 1] != b[j - 1]);
            let mut best = prev1[j]
                .saturating_add(1)
                .min(curr[j - 1].saturating_add(1))
                .min(prev1[j - 1].saturating_add(cost));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(prev2[j - 2].saturating_add(1));
            }
            curr[j] = best.min(inf);
        }
        std::mem::swap(&mut prev2, &mut prev1);
        std::mem::swap(&mut prev1, &mut curr);
    }
    (prev1[n] <= max as u32).then_some(prev1[n])
}

/// Best typo candidate: (distance, penalty, symbol range, description range).
type TypoBest = (u32, u32, Option<(usize, usize)>, Option<(usize, usize)>);

/// Best bounded typo match for one word across the symbol, display pair, base, quote and
/// description tokens. Only words of at least [`TYPO_MIN_WORD_CHARS`] characters qualify, and
/// typo hits always land in [`MatchTier::Typo`] so they never outrank exact matches.
fn best_typo(
    symbol: &CanonicalSymbol,
    context: &WordTypoContext<'_>,
    scratch: &mut RankScratch,
) -> Option<WordRank> {
    if !context.is_eligible() {
        return None;
    }
    let mut best: Option<TypoBest> = None;
    let mut consider = |distance: Option<u32>,
                        priority: u32,
                        symbol_range: Option<(usize, usize)>,
                        description_range: Option<(usize, usize)>| {
        if let Some(distance) = distance {
            let penalty = 10_000 + distance * 100 + priority * 10;
            let better = best.is_none_or(|(best_distance, best_penalty, ..)| {
                (distance, penalty) < (best_distance, best_penalty)
            });
            if better {
                best = Some((distance, penalty, symbol_range, description_range));
            }
        }
    };
    consider(
        context.distance(&scratch.sym, &mut scratch.counts),
        0,
        Some((0, scratch.sym.len())),
        None,
    );
    consider(
        context.distance(
            if scratch.display_same {
                &scratch.sym
            } else {
                &scratch.display
            },
            &mut scratch.counts,
        ),
        1,
        None,
        None,
    );
    if !scratch.base.is_empty() {
        consider(
            context.distance(&scratch.base, &mut scratch.counts),
            2,
            None,
            None,
        );
    }
    if !scratch.quote.is_empty() {
        consider(
            context.distance(&scratch.quote, &mut scratch.counts),
            3,
            None,
            None,
        );
    }
    let min_token_bytes = context.word.len().saturating_sub(context.max);
    for raw_token in symbol.description().split(is_separator) {
        if raw_token.len() < min_token_bytes {
            continue;
        }
        compact_into_plain(raw_token, &mut scratch.token);
        if scratch.token.is_empty() {
            continue;
        }
        let range = scratch
            .description
            .find(&scratch.token)
            .map(|start| (start, start + scratch.token.len()));
        consider(
            context.distance(&scratch.token, &mut scratch.counts),
            4,
            None,
            range,
        );
    }
    best.map(|(_, penalty, symbol_range, description_range)| WordRank {
        tier: MatchTier::Typo,
        penalty,
        symbol_range,
        description_range,
    })
}

/// Groups hits with the same compacted ticker into one collapsed/expanded group row when they
/// come from more than one source; single-source hits remain plain [`SearchRow::Hit`] rows.
/// Group order follows the incoming ranked hit order, and each group's hits stay in that order,
/// so output is deterministic. `expanded` holds tickers currently expanded by the user.
pub fn group_hits(hits: Vec<SearchHit>, expanded: &BTreeSet<String>) -> Vec<SearchRow> {
    let mut buckets: BTreeMap<String, Vec<SearchHit>> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for hit in hits {
        let key = compact_key(hit.symbol.symbol());
        if let Some(bucket) = buckets.get_mut(&key) {
            bucket.push(hit);
        } else {
            order.push(key.clone());
            buckets.insert(key, vec![hit]);
        }
    }
    let mut rows: Vec<SearchRow> = Vec::new();
    for key in order {
        let Some(bucket) = buckets.remove(&key) else {
            continue;
        };
        let source_count = bucket
            .iter()
            .map(|hit| hit.venue.as_str())
            .collect::<BTreeSet<_>>()
            .len();
        if bucket.len() > 1 && source_count > 1 {
            let Some(first) = bucket.first() else {
                continue;
            };
            let ticker = first.symbol.symbol().to_owned();
            rows.push(SearchRow::Group {
                ticker: ticker.clone(),
                hits: bucket,
                expanded: expanded.contains(&ticker),
            });
        } else {
            for hit in bucket {
                rows.push(SearchRow::Hit(Box::new(hit)));
            }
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
    let source = source.map(str::trim).filter(|code| !code.is_empty());
    catalog.market_types_present(source)
}

/// Exchange types present across the loaded catalogs (or one source), in fixed display order.
pub fn available_exchange_types(
    catalog: &SymbolCatalogStore,
    source: Option<&str>,
) -> Vec<ExchangeType> {
    let mut present = [false; 2];
    for venue in catalog.venues() {
        if source
            .map(str::trim)
            .filter(|code| !code.is_empty())
            .is_some_and(|filter| !venue.eq_ignore_ascii_case(filter))
        {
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
        let hits: Vec<SearchHit> = search_symbols(&catalog, "btcusdt", &SearchFilters::default())
            .into_iter()
            .filter(|hit| hit.tier == MatchTier::Exact)
            .collect();
        let collapsed = group_hits(hits.clone(), &BTreeSet::new());
        assert!(collapsed.iter().any(|row| matches!(
            row,
            SearchRow::Group { ticker, hits, expanded: false }
                if ticker == "BTCUSDT" && hits.len() >= 2
                    && hits.iter().all(|hit| compact_key(hit.symbol.symbol()) == "btcusdt")
        )));
        let expanded = group_hits(hits, &BTreeSet::from(["BTCUSDT".to_owned()]));
        assert!(expanded.iter().any(|row| matches!(
            row,
            SearchRow::Group { ticker, hits, expanded: true, .. }
                if ticker == "BTCUSDT" && hits.len() >= 2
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
