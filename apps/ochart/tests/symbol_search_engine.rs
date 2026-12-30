//! Engine-level acceptance tests for the pure multi-source symbol search engine (issue #85):
//! case/separator-insensitive matching, multi-word AND narrowing, `source:` prefixes, strict
//! tier ranking with bounded typo tolerance, char-boundary highlights, filters, source grouping
//! and fast local filtering over a 50,000-symbol synthetic catalog. No UI, IO or platform code.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use ochart::state::VenueInfo;
use ochart::symbol_catalog::SymbolCatalogStore;
use ochart::symbol_search::{
    MatchTier, SearchFilters, SearchHit, SearchRow, available_categories, available_exchange_types,
    available_market_types, available_sources, compact_key, failed_source_notices, group_hits,
    parse_query, search_symbols,
};
use ochart_adapters::{
    AssetClass, CanonicalSymbol, ContractStyle, ExchangeType, Expiry, MarketType, VolumeUnit,
};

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

fn symbol(
    venue: &str,
    ticker: &str,
    base: &str,
    quote: &str,
    description: &str,
    market: MarketType,
) -> CanonicalSymbol {
    CanonicalSymbol::new_with_metadata(
        venue,
        ticker,
        ticker,
        ticker,
        base,
        quote,
        description,
        market,
    )
    .expect("valid synthetic symbol")
}

fn catalog() -> SymbolCatalogStore {
    let info = vec![
        venue("BINANCE", ExchangeType::Centralized),
        venue("COINBASE", ExchangeType::Centralized),
        venue("OKX", ExchangeType::Centralized),
        venue("HYPERLIQUID", ExchangeType::Decentralized),
        venue("DERIBIT", ExchangeType::Centralized),
    ];
    let mut store = SymbolCatalogStore::from_venue_info(&info);
    store.apply_cache(
        "BINANCE",
        vec![
            symbol(
                "BINANCE",
                "BTCUSDT",
                "BTC",
                "USDT",
                "Bitcoin / USDT",
                MarketType::Spot,
            ),
            symbol(
                "BINANCE",
                "ETHUSDT",
                "ETH",
                "USDT",
                "Ether / USDT",
                MarketType::Spot,
            ),
            symbol(
                "BINANCE",
                "XBTCPERP",
                "XBTC",
                "USD",
                "Bitcoin Perpetual",
                MarketType::Perpetual,
            ),
            symbol(
                "BINANCE",
                "BITCOINUSD",
                "BITCOIN",
                "USD",
                "Bitcoin / U.S. Dollar",
                MarketType::Spot,
            ),
            symbol(
                "BINANCE",
                "SOLUSDT",
                "SOL",
                "USDT",
                "Solana / USDT",
                MarketType::Spot,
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
                "BTC",
                "USD",
                "Bitcoin / U.S. Dollar",
                MarketType::Spot,
            ),
            symbol(
                "COINBASE",
                "BTCUSDT",
                "BTC",
                "USDT",
                "Bitcoin / USDT",
                MarketType::Spot,
            ),
            symbol(
                "COINBASE",
                "ÉTHER/USD",
                "ÉTHER",
                "USD",
                "Éther / U.S. Dollar",
                MarketType::Spot,
            ),
        ],
        1,
    );
    store.apply_cache(
        "OKX",
        vec![
            symbol(
                "OKX",
                "BTC-USDT",
                "BTC",
                "USDT",
                "Bitcoin / USDT",
                MarketType::Spot,
            ),
            symbol(
                "OKX",
                "ETH-BTC",
                "ETH",
                "BTC",
                "Ether / Bitcoin",
                MarketType::Spot,
            ),
        ],
        1,
    );
    store.apply_cache(
        "HYPERLIQUID",
        vec![
            symbol(
                "HYPERLIQUID",
                "BTC",
                "BTC",
                "USD",
                "Bitcoin Perpetual",
                MarketType::Perpetual,
            ),
            symbol(
                "HYPERLIQUID",
                "ETH",
                "ETH",
                "USD",
                "Ether Perpetual",
                MarketType::Perpetual,
            ),
        ],
        1,
    );
    store.apply_cache(
        "DERIBIT",
        vec![symbol(
            "DERIBIT",
            "BTC-27MAR26",
            "BTC",
            "USD",
            "BTC 27MAR26 Future",
            MarketType::Future,
        )],
        1,
    );
    store
}

type HitIdentity = (
    String,
    String,
    MatchTier,
    u32,
    Vec<(usize, usize)>,
    Vec<(usize, usize)>,
);

fn identity(hit: &SearchHit) -> HitIdentity {
    (
        hit.venue.clone(),
        hit.symbol.symbol().to_owned(),
        hit.tier,
        hit.score,
        hit.symbol_highlights.clone(),
        hit.description_highlights.clone(),
    )
}

fn assert_valid_highlights(text: &str, ranges: &[(usize, usize)]) {
    let mut previous_end = 0;
    for &(start, end) in ranges {
        assert!(
            start >= previous_end && start <= end && end <= text.len(),
            "range {start}..{end} invalid for {text:?} (previous end {previous_end})"
        );
        assert!(
            text.is_char_boundary(start) && text.is_char_boundary(end),
            "range {start}..{end} not on a char boundary of {text:?}"
        );
        previous_end = end;
    }
}

#[test]
fn case_and_separator_variants_produce_identical_results() {
    let store = catalog();
    let baseline = search_symbols(&store, "btcusdt", &SearchFilters::default());
    assert!(!baseline.is_empty());
    let expected: Vec<_> = baseline.iter().map(identity).collect();
    for query in [
        "BTCUSDT", "btc/usdt", "BTC-USDT", "btc_usdt", "BTC.USDT", "btc:usdt",
    ] {
        let hits = search_symbols(&store, query, &SearchFilters::default());
        assert_eq!(
            hits.iter().map(identity).collect::<Vec<_>>(),
            expected,
            "query {query}"
        );
        assert_eq!(hits[0].tier, MatchTier::Exact, "query {query}");
    }
    assert_eq!(
        parse_query(&store, "  BiNaNcE : bTc/uSdT  "),
        ochart::symbol_search::ParsedQuery {
            source: Some("BINANCE".to_owned()),
            words: vec!["btcusdt".to_owned()],
        }
    );
}

#[test]
fn multiple_words_narrow_by_and_across_symbol_and_description_fields() {
    let store = catalog();
    let hits = search_symbols(&store, "bitcoin usd", &SearchFilters::default());
    assert!(!hits.is_empty());
    for hit in &hits {
        let fields = [
            hit.symbol.symbol(),
            hit.symbol.display_name(),
            hit.symbol.description(),
            hit.symbol.base(),
            hit.symbol.quote(),
        ];
        let compact: Vec<String> = fields.iter().map(|field| compact_key(field)).collect();
        assert!(compact.iter().any(|field| field.contains("bitcoin")));
        assert!(compact.iter().any(|field| field.contains("usd")));
    }
    assert!(hits.iter().any(|hit| hit.symbol.symbol() == "BITCOINUSD"));
    assert!(hits.iter().any(|hit| hit.symbol.symbol() == "BTC-USD"));
    assert!(
        search_symbols(&store, "bitcoin ethereum", &SearchFilters::default()).is_empty(),
        "every word must match"
    );
    for hit in &hits {
        assert_valid_highlights(hit.symbol.symbol(), &hit.symbol_highlights);
        assert_valid_highlights(hit.symbol.description(), &hit.description_highlights);
    }
}

#[test]
fn source_prefix_restricts_case_insensitively_and_unknown_prefix_is_ordinary_text() {
    let store = catalog();
    let hits = search_symbols(&store, "hYpErLiQuId:btc", &SearchFilters::default());
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].venue, "HYPERLIQUID");
    assert_eq!(hits[0].symbol.symbol(), "BTC");
    assert_eq!(hits[0].tier, MatchTier::Exact);

    // A query prefix overrides a conflicting source filter.
    let filters = SearchFilters {
        source: Some("BINANCE".to_owned()),
        ..SearchFilters::default()
    };
    let override_hits = search_symbols(&store, "okx:btc", &filters);
    assert!(!override_hits.is_empty());
    assert!(override_hits.iter().all(|hit| hit.venue == "OKX"));

    // Unknown prefix is treated as ordinary text (colon is a separator).
    let unknown = parse_query(&store, "mystery:btc");
    assert_eq!(unknown.source, None);
    assert_eq!(unknown.words, vec!["mysterybtc"]);
    assert!(search_symbols(&store, "mystery:btc", &SearchFilters::default()).is_empty());
}

#[test]
fn ranking_is_strictly_exact_prefix_substring_name_typo_and_deterministic() {
    let store = catalog();
    let cases: &[(&str, MatchTier, &str)] = &[
        ("btc", MatchTier::Exact, "BTC"),
        ("btcus", MatchTier::SymbolPrefix, "BTC-USD"),
        ("tcu", MatchTier::SymbolSubstring, "BTC-USD"),
        ("dollar", MatchTier::Name, "ÉTHER/USD"),
        ("btcusdtx", MatchTier::Typo, "BTCUSDT"),
    ];
    for &(query, expected_tier, expected_ticker) in cases {
        let hits = search_symbols(&store, query, &SearchFilters::default());
        assert!(!hits.is_empty(), "query {query}");
        assert_eq!(hits[0].tier, expected_tier, "query {query}");
        assert_eq!(
            hits[0].symbol.symbol(),
            expected_ticker,
            "query {query}; hits: {:?}",
            hits.iter()
                .take(4)
                .map(|h| (h.venue.as_str(), h.symbol.symbol(), h.tier, h.score))
                .collect::<Vec<_>>()
        );
        for pair in hits.windows(2) {
            assert!(
                pair[0].tier <= pair[1].tier,
                "tier order broken for {query}: {:?} then {:?}",
                pair[0].tier,
                pair[1].tier
            );
            if pair[0].tier == pair[1].tier {
                assert!(
                    pair[0].score <= pair[1].score,
                    "score order broken for {query}"
                );
            }
        }
        assert_eq!(
            hits.iter().map(identity).collect::<Vec<_>>(),
            search_symbols(&store, query, &SearchFilters::default())
                .iter()
                .map(identity)
                .collect::<Vec<_>>(),
            "deterministic order for {query}"
        );
    }
}

#[test]
fn typo_tolerance_handles_substitution_transposition_and_two_edits_but_never_beats_exact() {
    let store = catalog();
    // Substitution (1 edit), adjacent transposition (1 edit), and 2 edits.
    for query in ["btcusdtz", "btcsudt", "btcusdtxy"] {
        let hits = search_symbols(&store, query, &SearchFilters::default());
        assert!(!hits.is_empty(), "typo query {query}");
        assert_eq!(hits[0].tier, MatchTier::Typo, "typo query {query}");
        assert_eq!(hits[0].symbol.symbol(), "BTCUSDT", "typo query {query}");
    }
    // Words shorter than 3 chars never enter the typo tier.
    assert!(search_symbols(&store, "xx", &SearchFilters::default()).is_empty());
    // More than 2 edits are rejected.
    assert!(search_symbols(&store, "qqqqqqqq", &SearchFilters::default()).is_empty());

    // Add an exact match alongside typo candidates: exact always ranks first.
    let mut exact_store = catalog();
    let extra = vec![symbol(
        "BINANCE",
        "BITCOINN",
        "BITCOINN",
        "USD",
        "Bitcoin / USDT",
        MarketType::Spot,
    )];
    exact_store.apply_cache(
        "BINANCE",
        {
            let mut symbols = exact_store
                .get("BINANCE")
                .expect("binance catalog")
                .symbols()
                .to_vec();
            symbols.extend(extra);
            symbols
        },
        1,
    );
    let hits = search_symbols(&exact_store, "bitcoinn", &SearchFilters::default());
    assert!(!hits.is_empty());
    assert_eq!(hits[0].tier, MatchTier::Exact);
    assert_eq!(hits[0].symbol.symbol(), "BITCOINN");
    assert_eq!(
        hits.iter()
            .filter(|hit| hit.tier == MatchTier::Exact)
            .count(),
        1
    );
    assert!(hits.iter().skip(1).all(|hit| hit.tier == MatchTier::Typo));
}

#[test]
fn highlights_are_valid_char_boundary_ranges_in_original_strings() {
    let store = catalog();
    let queries = [
        "btc/usdt",
        "bitcoin dollar",
        "ether",
        "éther",
        "btcusdd",
        "dollar",
    ];
    for query in queries {
        let hits = search_symbols(&store, query, &SearchFilters::default());
        assert!(!hits.is_empty(), "query {query}");
        for hit in &hits {
            assert_valid_highlights(hit.symbol.symbol(), &hit.symbol_highlights);
            assert_valid_highlights(hit.symbol.description(), &hit.description_highlights);
        }
    }

    // Unicode multi-byte characters: bold slices map back to whole characters.
    let unicode = search_symbols(&store, "éther", &SearchFilters::default());
    let hit = unicode
        .iter()
        .find(|hit| hit.symbol.symbol() == "ÉTHER/USD")
        .expect("unicode symbol matches case-insensitively");
    let symbol_range = hit
        .symbol_highlights
        .first()
        .copied()
        .expect("symbol highlight");
    assert_eq!(
        &hit.symbol.symbol()[symbol_range.0..symbol_range.1],
        "ÉTHER"
    );
    let description_range = hit
        .description_highlights
        .first()
        .copied()
        .expect("description highlight");
    assert_eq!(
        &hit.symbol.description()[description_range.0..description_range.1],
        "Éther"
    );
}

#[test]
fn filters_and_available_helpers_reflect_only_loaded_catalogs() {
    let mut store = catalog();
    assert_eq!(available_categories(&store), vec![AssetClass::Crypto]);
    assert_eq!(
        available_sources(&store),
        vec!["BINANCE", "COINBASE", "DERIBIT", "HYPERLIQUID", "OKX"]
    );
    assert_eq!(
        available_market_types(&store, None),
        vec![MarketType::Spot, MarketType::Perpetual, MarketType::Future]
    );
    assert_eq!(
        available_market_types(&store, Some("coinbase")),
        vec![MarketType::Spot]
    );
    assert_eq!(
        available_market_types(&store, Some("DERIBIT")),
        vec![MarketType::Future]
    );
    assert_eq!(
        available_market_types(&store, Some("   ")),
        available_market_types(&store, None)
    );
    assert_eq!(
        available_exchange_types(&store, None),
        vec![ExchangeType::Centralized, ExchangeType::Decentralized]
    );
    assert_eq!(
        available_exchange_types(&store, Some("HYPERLIQUID")),
        vec![ExchangeType::Decentralized]
    );
    assert_eq!(
        available_exchange_types(&store, Some("BINANCE")),
        vec![ExchangeType::Centralized]
    );

    let filters = SearchFilters {
        category: Some(AssetClass::Crypto),
        source: Some("HYPERLIQUID".to_owned()),
        market_type: Some(MarketType::Perpetual),
        exchange_type: Some(ExchangeType::Decentralized),
    };
    let hits = search_symbols(&store, "btc", &filters);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].venue, "HYPERLIQUID");
    assert!(
        search_symbols(
            &store,
            "btc",
            &SearchFilters {
                market_type: Some(MarketType::Future),
                ..filters
            }
        )
        .is_empty()
    );

    store.apply_failed("OKX", "HTTP 503: service unavailable".to_owned());
    assert_eq!(
        failed_source_notices(&store),
        vec!["OKX: HTTP 503: service unavailable"]
    );
    assert!(!search_symbols(&store, "btc", &SearchFilters::default()).is_empty());
}

#[test]
fn group_hits_collapses_cross_source_tickers_deterministically_with_expanded_flag() {
    let store = catalog();
    let hits: Vec<SearchHit> = search_symbols(&store, "btcusdt", &SearchFilters::default())
        .into_iter()
        .filter(|hit| hit.tier == MatchTier::Exact)
        .collect();
    assert_eq!(hits.len(), 3, "Binance, Coinbase and OKX BTCUSDT variants");
    let collapsed = group_hits(hits.clone(), &BTreeSet::new());
    assert_eq!(collapsed.len(), 1);
    let SearchRow::Group {
        ticker,
        hits: group,
        expanded,
    } = &collapsed[0]
    else {
        panic!("expected a collapsed group");
    };
    assert_eq!(ticker, "BTCUSDT");
    assert!(!expanded);
    assert_eq!(group.len(), 3);
    assert_eq!(
        group
            .iter()
            .map(|hit| hit.venue.as_str())
            .collect::<Vec<_>>(),
        vec!["BINANCE", "COINBASE", "OKX"]
    );
    assert_eq!(collapsed[0].ticker(), "BTCUSDT");
    assert_eq!(collapsed[0].len(), 3);
    assert!(!collapsed[0].is_empty());
    assert_eq!(
        collapsed[0].primary_hit().map(|hit| hit.venue.as_str()),
        Some("BINANCE")
    );

    let expanded = group_hits(hits, &BTreeSet::from(["BTCUSDT".to_owned()]));
    assert!(matches!(
        &expanded[0],
        SearchRow::Group { expanded: true, hits, .. } if hits.len() == 3
    ));

    // Single-source hits remain plain rows, preserving deterministic rank order.
    let single = group_hits(
        search_symbols(&store, "sol", &SearchFilters::default()),
        &BTreeSet::new(),
    );
    assert_eq!(single.len(), 1);
    assert!(matches!(&single[0], SearchRow::Hit(hit) if hit.symbol.symbol() == "SOLUSDT"));
    assert_eq!(single[0].len(), 1);
    assert_eq!(
        single[0].primary_hit().map(|hit| hit.venue.as_str()),
        Some("BINANCE")
    );
}

#[test]
fn fifty_thousand_synthetic_symbols_filter_locally_under_100_ms() {
    let info = vec![venue("BINANCE", ExchangeType::Centralized)];
    let mut store = SymbolCatalogStore::from_venue_info(&info);
    let symbols: Vec<CanonicalSymbol> = (0..50_000)
        .map(|index| {
            let base = format!("SYM{index:05}");
            let ticker = format!("{base}USDT");
            symbol(
                "BINANCE",
                &ticker,
                &base,
                "USDT",
                &format!("Synthetic {index:05} / USDT"),
                MarketType::Spot,
            )
        })
        .collect();
    assert_eq!(symbols.len(), 50_000);
    store.apply_cache("BINANCE", symbols, 1);
    assert_eq!(store.total_symbols(), 50_000);

    // Warm up once so the measurement covers filtering rather than first-time page-in.
    let _ = search_symbols(&store, "sym42000usdt", &SearchFilters::default());
    let started = Instant::now();
    let hits = search_symbols(&store, "sym42000usdt", &SearchFilters::default());
    let elapsed = started.elapsed();
    eprintln!("50,000-symbol local search: {elapsed:?}");
    assert_eq!(hits[0].tier, MatchTier::Exact);
    assert_eq!(hits[0].symbol.symbol(), "SYM42000USDT");
    assert_eq!(
        hits.iter()
            .filter(|hit| hit.tier == MatchTier::Exact)
            .count(),
        1
    );
    // The 100 ms budget applies to the shipped release build; debug builds are ~3-5x slower.
    let budget = if cfg!(debug_assertions) {
        Duration::from_millis(1_200)
    } else {
        Duration::from_millis(100)
    };
    assert!(
        elapsed < budget,
        "search took {elapsed:?} (budget {budget:?})"
    );

    // A multi-word name + quote query also stays within the same budget.
    let started = Instant::now();
    let named = search_symbols(&store, "synthetic 42000usdt", &SearchFilters::default());
    let elapsed = started.elapsed();
    eprintln!("50,000-symbol multi-word search: {elapsed:?}");
    assert_eq!(named[0].symbol.symbol(), "SYM42000USDT");
    assert!(
        elapsed < budget,
        "multi-word search took {elapsed:?} (budget {budget:?})"
    );
}
#[test]
fn identical_ticker_spot_perp_and_future_are_distinct_searchable_identities() {
    let info = vec![venue("BINANCE", ExchangeType::Centralized)];
    let mut store = SymbolCatalogStore::from_venue_info(&info);
    let expiry = Expiry::parse("2026-03-27").expect("expiry");
    let spot = CanonicalSymbol::for_instrument(
        "BINANCE",
        "BTCUSDT",
        "BTCUSDT",
        "BTC/USDT",
        "BTC",
        "USDT",
        "BTC / USDT",
        MarketType::Spot,
        None,
        ContractStyle::Spot,
        VolumeUnit::BaseAsset,
        None,
    )
    .expect("spot");
    let perp = CanonicalSymbol::for_instrument(
        "BINANCE",
        "BTCUSDT",
        "BTCUSDT",
        "BTC/USDT PERP",
        "BTC",
        "USDT",
        "BTC Perpetual",
        MarketType::Perpetual,
        None,
        ContractStyle::Linear,
        VolumeUnit::BaseAsset,
        None,
    )
    .expect("perp");
    let future = CanonicalSymbol::for_instrument(
        "BINANCE",
        "BTCUSDT",
        "BTCUSDT_270326",
        "BTC/USDT 27MAR26",
        "BTC",
        "USDT",
        "BTC 27MAR26 Future",
        MarketType::Future,
        Some(expiry),
        ContractStyle::Linear,
        VolumeUnit::Contracts,
        Some(100.0),
    )
    .expect("future");
    store.apply_cache(
        "BINANCE",
        vec![future.clone(), spot.clone(), perp.clone()],
        1,
    );

    assert_eq!(
        available_market_types(&store, Some("BINANCE")),
        vec![MarketType::Spot, MarketType::Perpetual, MarketType::Future]
    );
    let all = search_symbols(&store, "BTCUSDT", &SearchFilters::default());
    assert_eq!(all.len(), 3, "one row per full instrument identity");
    assert_eq!(
        all.iter()
            .map(|hit| (hit.symbol.market_type(), hit.symbol.expiry()))
            .collect::<Vec<_>>(),
        vec![
            (MarketType::Spot, None),
            (MarketType::Perpetual, None),
            (MarketType::Future, Some(expiry)),
        ]
    );
    let filtered = search_symbols(
        &store,
        "BTCUSDT",
        &SearchFilters {
            market_type: Some(MarketType::Perpetual),
            ..SearchFilters::default()
        },
    );
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].symbol, perp);
    let dated = search_symbols(
        &store,
        "BTCUSDT",
        &SearchFilters {
            market_type: Some(MarketType::Future),
            ..SearchFilters::default()
        },
    );
    assert_eq!(dated.len(), 1);
    assert_eq!(dated[0].symbol, future);

    let rows = group_hits(all, &BTreeSet::new());
    assert_eq!(rows.len(), 3, "same-source identities are never collapsed");
    assert_eq!(rows[0].primary_hit().map(|hit| &hit.symbol), Some(&spot));
}
