# OChart Keyless Venue Adapters (Wave 1)

> Scope: crates/ochart-adapters, fixtures/providers and this guide. Issue #26 tracks/refs #9.
> Terms snapshot: **2026-12-25** (docs/data-sources.md, ADR 0004); official derivative
> endpoints, market types, volume units and rate-limit notes re-checked **2026-12-30** (issue #96).
> Keyless is not licence-free: these adapters are for a private local OChart instance only.
> Re-check venue terms, limits and endpoints before changing an adapter or shipping a release.

## 1. What shipped

Wave 1 of M4 provides seven keyless public crypto venue adapters behind one VenueAdapter
contract, plus the deterministic synthetic PlaceholderAdapter (unchanged, still implementing
ochart-sdk DataAdapter):

| Venue | Adapter id | Venue code | REST base | WebSocket base |
| --- | --- | --- | --- | --- |
| Binance | binance | BINANCE | https://data-api.binance.vision | wss://data-stream.binance.vision |
| Bybit | bybit | BYBIT | https://api.bybit.com | wss://stream.bybit.com |
| OKX | okx | OKX | https://www.okx.com | wss://ws.okx.com |
| Coinbase | coinbase | COINBASE | https://api.coinbase.com | wss://advanced-trade-ws.coinbase.com |
| Kraken | kraken | KRAKEN | https://api.kraken.com | wss://ws.kraken.com/v2 |
| Hyperliquid | hyperliquid | HYPERLIQUID | https://api.hyperliquid.xyz | wss://api.hyperliquid.xyz/ws |
| Deribit | deribit | DERIBIT | https://www.deribit.com | wss://www.deribit.com/ws/api/v2 |

- No API keys, accounts, secrets, signatures or listening sockets are used. Every request goes
  directly from the local app through our own ochart-net HTTP/1.1 and RFC 6455 WebSocket clients.
- Binance defaults to the market-data-only hosts data-api.binance.vision and
  data-stream.binance.vision.
- The placeholder adapter stays available as ochart_adapters::PlaceholderAdapter (an
  ochart-sdk DataAdapter). The venue registry is separate.
- **App wiring (merged, beta-hardening #52, live speed #57 and realtime #71):** `apps/ochart/src/live_feed.rs`
  uses this registry on background history/WebSocket worker threads, normalizing updates
  through `SeriesStore` and exposing explicit per-pane feed states (see
  [docs/user-guide.md](user-guide.md) section 10). Live updates travel over the venue
  WebSocket only - there is no REST polling while a socket streams; REST history is fetched
  for the initial batch, scroll-left older pages and gap backfill. Every frame drains all
  queued socket messages and applies one coalesced batch per pane (closed bars appended in
  place through `Chart::append_live_bars` / `SeriesData::push_closed`, the latest forming
  bar committed once, scales refreshed once, studies submitted at most once and fed only the
  appended bars through a worker-side closed-history mirror), with cumulative coalescing
  counters (`App::live_update_stats`) and per-message receipt/apply latency samples
  (`App::take_live_latency_samples`). The socket worker retries transient network/socket
  failures for as long as the pane is active with capped exponential backoff
  (`backoff_base_ms` 250 ms -> `backoff_max_ms` 5 s), reports `Reconnecting { attempt }`
  immediately when an attempt fails, resets the count after a successful connection and only
  reports `Fatal`/`OFFLINE` for non-retryable URL/request/unsupported-endpoint errors; an
  unavailable adapter or failed history fetch stays `ERROR`/`OFFLINE` with Retry. Every
  reconnect (and the first open when a bar should already have closed) spawns a gap-refetch
  worker that retries with the same capped backoff until it succeeds or the feed is
  cancelled. Live panes request a small first batch
  (`LIVE_INITIAL_HISTORY_BARS` = 299 closed bars, which with the forming bucket fits one
  300-candle OKX page and Coinbase's 350-candle page, so every venue's first batch is a single
  REST request) and page older bars in on demand when the chart is panned/zoomed to its left
  edge (cutoff = oldest loaded bar, 500 bars per page, stops on a short/empty page or the
  adapter depth cap; failed pages back off 2 s doubling to 30 s with automatic recovery). The
  history, older-page, gap-refetch and socket workers share one long-lived keep-alive
  `HttpClient` and one cached adapter instance per venue. The socket worker starts in parallel
  with the history fetch (early updates/states buffered and applied in order once history
  lands, with the latest socket state always winning), sends `adapter.keepalive_message()` at
  `subscription.keepalive_interval_ms` whenever the socket is idle (via
  `ochart_net::WebSocket::read_message_timeout`), and on every reconnect (plus once on the
  first connection when a bar should already have closed since the initial history fetch,
  evaluated once the socket has opened and the REST history and app clock are known) refetches
  recent REST history covering the gap on a separate worker so socket reads are never blocked,
  merging it with `ochart_data::merge_history(KeepExisting)`. Closed
  history is cached per series under `workspace\live-cache` for instant cached revisits
  (see [docs/benchmarks.md](benchmarks.md) 5.2 for before/after latency). Automated tests use
  local mock HTTP/WebSocket servers (including keepalive, outage gap-heal, slow older-page
  pagination, cached previews/offline behavior, restart/TTL and latency budgets); the manual
  1-hour real-endpoint soak per venue remains an open release check.
- **Tick timeframes and trade feeds (issue #72):** `VenueDescriptor::trade_history` declares
  honest per-venue trade support — `TradeHistorySupport::{None, StreamOnly, Recent{max_trades},
  TimeRange{max_trades}}` — with a required `trade_history_note`. All seven wave-1 venues publish
  a trade stream; Binance and Deribit add a time-ranged REST history (paged backwards with an
  end-time cursor). Bybit, OKX and Kraken expose a recent-trades endpoint only, and OChart uses
  Coinbase's public market ticker snapshot (capped by the live endpoint at 100 trades per
  response) as recent-only too; older tick bars are unavailable on those four venues in OChart
  and the app marks pagination exhausted with an explicit note. Hyperliquid is stream-only (no
  public REST trade history; trades missed while disconnected
  cannot be backfilled and the app reports that gap honestly). `VenueAdapter` gained defaulted
  `trade_subscription`, `parse_ws_trades`, `trade_history_request`, `parse_trade_history` and
  `fetch_trade_history` methods; `validate_series` accepts tick timeframes (`1T`/`10T`/custom
  `<N>T`, 1..=1,000,000 trades per bar) only when the venue declares a trade feed, and candle
  request/stream paths reject tick series clearly. `apps/ochart` builds N-trade bars on the UI
  thread with `ochart_data::TickBarBuilder`, shows a history-start marker at the first loaded
  trade, hides the candle countdown, disables tick entries in the timeframe dropdown for demo,
  dataset and unsupported sources (falling back to 1m when switching to such a source) and offers
  a Custom tick bar size dialog.
- **Symbol discovery, metadata and source clock (issues #55, #69):** every adapter implements
  `fetch_symbols` (`symbols_request` + `parse_symbols`, overridden for Bybit/Coinbase cursor
  pagination), exposes a description (spot pair label, Hyperliquid/Deribit perpetual or
  Deribit dated future) and `MarketType` per `CanonicalSymbol`, and provides the server-clock
  helper (`server_time_request` + `parse_server_time_response` + `fetch_server_time`).
  `apps/ochart/src/symbol_catalog.rs` runs discovery on background
  `ochart-symbols-<venue>` worker threads (startup prewarm of every venue, at most 3 at once),
  caches each venue's list in `workspace/symbols-<venue>.cache` format v2 with v1 fallback
  (atomic temp + `sync_all` + rename, 24 h TTL, stale-while-revalidate), serves the centred
  multi-source popup search (exact > prefix > contains across symbol/description/display/base,
  source and market filters, no result cap) and keeps the top-bar venue search (exact > prefix >
  contains, separators ignored, capped at 30 symbols plus a status/retry row); see section 3 and
  [docs/user-guide.md](user-guide.md) section 4.

## 2. Public API

All public items are re-exported from crates/ochart-adapters/src/lib.rs and carry rustdoc.

### VenueAdapter trait

| Method | Purpose |
| --- | --- |
| descriptor() | Static VenueDescriptor metadata for the venue. |
| default_symbols() / canonical_symbol(input) / search_symbols(query, limit) | Canonical symbol mapping and search. |
| validate_series(&SeriesKey) | Checks venue code, canonical symbol and mapped timeframe. |
| max_history_bars(Timeframe) | Hard cap for fetch_history on that timeframe (derived timeframes divide the base-bar budget by the aggregation ratio). |
| history_request(series, limit, end_time) | Builds one bounded HttpRequest for up to limit target bars at or before end_time (or latest). |
| parse_history(series, body) | Parses one REST body into chronological BarUpdate values tagged with the requested series. Closed updates precede any forming update. |
| fetch_history(client, series, limit, end_time, cancel) | Pages backwards from the cutoff, respects the rate limiter and returns up to limit closed bars plus the forming bar containing the cutoff when the venue provides it. |
| live_subscription(series) | Builds the LiveSubscription (WebSocket URL, headers, subscribe frames, keepalive interval). |
| handle_ws_message(series, text) | Maps one venue text frame to zero or more BarUpdates. Unrelated channels, acknowledgements and heartbeats return an empty vector; malformed frames and venue error frames return AdapterError. |
| keepalive_message() | Optional client keepalive text to send at the subscription interval when idle. |
| throttle_history_request(cancel) | Token-bucket wait before a history request. |
| symbols_request() | Builds the first bounded REST request for instrument-list discovery (None by default; implemented for all seven venues). |
| parse_symbols(body) | Parses one instrument-list payload into sorted, deduplicated CanonicalSymbols in the venue's documented tradable scope; every returned symbol round-trips through canonical_symbol(), validates for every mapped timeframe, and builds a history request and a live subscription. Default returns an unsupported error. |
| fetch_symbols(client, cancel) | Fetches the complete tradable list. Default sends symbols_request() through the adapter throttle/cancellation, requires HTTP 2xx and calls parse_symbols(); Bybit and Coinbase override it to follow their pagination cursor (`nextPageCursor` / `pagination.next_cursor`) within MAX_SYMBOL_PAGES = 32 pages. |
| server_time_request() | Builds the bounded venue server-clock request (10 s timeout, 64 KiB cap; None by default, implemented for all seven venues). |
| parse_server_time_response(response) | Parses a server-clock HTTP response into UTC epoch milliseconds (Hyperliquid falls back to the HTTP Date header only for its expected HTTP 422; other non-2xx statuses and malformed 2xx bodies are errors). Default returns an unsupported error. |
| fetch_server_time(client, cancel) | Sends server_time_request() through the caller's HttpClient (cancellation aware, not throttled by the history limiter) and parses the response; returns UTC epoch milliseconds. |
| trade_subscription(series) | Builds the live WebSocket trade subscription for a tick series (unimplemented default returns an error). |
| parse_ws_trades(series, text) | Parses trade frames into validated core Trade values in payload order; acknowledgements/heartbeats/other symbols return an empty vector. |
| trade_history_request(series, limit, end_time) | Builds one bounded REST request for trade history; end_time is only accepted by TimeRange venues. |
| parse_trade_history(series, body) | Parses one trade-history payload into validated Trade values. |
| fetch_trade_history(client, series, limit, end_time, cancel) | Default shared implementation: validates the tick series, enforces the descriptor cap and paging capability, honours the history throttle and cancellation, requires HTTP 2xx, sorts ascending, deduplicates and returns at most limit trades at or before end_time. |

### Supporting types

- **VenueDescriptor** (builder-validated): id, venue_code, display_name, asset_class,
  supports_history/supports_live, eight IntervalSupport entries, history_note, rate_limits,
  terms_class, attribution_text, terms_snapshot_date, docs_url, local_use_notice,
  payload_notes. The builder rejects missing/duplicate timeframes, invalid derived pairs,
  empty metadata, bad snapshot dates or rate limits outside documented budgets.
- **IntervalSupport / IntervalMode**: each OChart timeframe maps to a venue interval code and
  either IntervalMode::Native or IntervalMode::Derived { base } with an exact duration ratio.
  Tick timeframes are not part of `Timeframe::ALL` or the descriptor interval map: they are a
  separate trade-feed capability described by `TradeHistorySupport`.
- **TradeHistorySupport**: `None` (no trade feed), `StreamOnly` (live trades only),
  `Recent { max_trades }` (newest trades only, no older paging) or `TimeRange { max_trades }`
  (pageable backwards with an end-time cursor). Helper methods: `is_supported`,
  `supports_history`, `max_trades`, `paginates`, `code`. The descriptor validates the cap
  (1..=10,000) and requires a non-empty note whenever a feed is declared.
- **RateLimitSpec / RateLimitBasis**: a spec carries either a venue-published keyless budget
  (RateLimitBasis::Published via new(requests, window, burst, client rate, client burst, note);
  construction fails unless the client budget stays within the published budget and
  within_documented_limits() reports it) or an explicit fallback for venues without a published
  budget (RateLimitBasis::UnpublishedFallback via unpublished(name, client rate, client burst,
  note); every documented_* getter returns None, no figures are synthesized, and
  within_documented_limits() is false). Coinbase REST history and Deribit history use the
  fallback basis; the other five venues use Published snapshot figures. build_limiter() returns
  an ochart-net RateLimiter built from the client budget.
- **CanonicalSymbol**: venue, canonical symbol (SeriesKey symbol), venue_symbol (native API
  identifier), display_name, base, quote; label() and series_key(timeframe).
- **LiveSubscription**: public fields ws_url: Url, headers, subscribe_messages,
  keepalive_interval_ms and open(timeout_ms, cancel), which connects through ochart-net and
  sends the subscribe frames.
- **AdapterRegistry / AdapterBuildResult**: AdapterRegistry::wave1() constructs every adapter
  in isolation (order: Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit). A failed
  constructor is recorded in failures() and never prevents the other adapters from registering;
  by_venue(venue_or_id) looks up by uppercase venue code or lowercase id. From_results is
  public so tests (and the app) can register custom/experimental adapters with the same
  isolation.
- **wave1_adapters()** returns the seven constructed adapters; **adapter_for_venue(name)**
  looks one up.
- Every adapter has new() (production endpoints) and with_endpoints(rest_base, ws_base)
  (validated http/https and ws/wss bases for local mock servers and diagnostics).

### Timeframe model and derived bars

OChart bar timestamps are UTC epoch milliseconds of the bar open time, aligned to epoch-based
buckets in ochart-core/ochart-data. In particular **W1 buckets start Thursday 00:00 UTC**
(1970-01-01 was a Thursday) and D1/H4 buckets start at 00:00 UTC.

- Any closed bar emitted by fetch_history is verified to be bucket-aligned for the requested
  timeframe; misaligned venue data fails explicitly instead of being stored.
- Derived timeframes use ochart-data aggregation so closed target bars only appear for complete
  buckets, and forming target bars aggregate the forming base bar with earlier closed base bars
  in the same bucket.
- fetch_history classifies parsed bars against the cutoff: a bar whose bucket ends at or before
  the cutoff is Closed, and a bar returned in the bucket containing the cutoff becomes
  provisional Forming (or stays Forming when the venue flagged it). BarUpdates explicitly
  flagged Forming by the venue are never promoted to closed history; provisional bars outside
  the as-of bucket are dropped with the rest of the pagination sweep.
- Derived timeframes are produced by parse_history aggregating base candles, so a derived
  target emits a forming bar only when the venue payload supplied a forming base candle (for
  example OKX W1 from confirm=0 daily candles). Derived REST history built only from closed
  base candles - Binance and Bybit W1 aggregated from flagless 1d/D candles, and Coinbase and
  Deribit derived timeframes - returns complete closed buckets only with no forming update;
  live forming bars for those series come from the WebSocket stream.
- limit counts closed bars; the forming update for the as-of bucket is additional.
- Older-history pagination cutoff: pass the oldest already-loaded bar's open time as
  `end_time`. Bars strictly older than it come back Closed; the cutoff bucket itself (if the
  venue returns it) is classified Forming and ignored by the app's prepend path. (Passing
  `oldest - 1` would classify the immediately preceding bar as provisional and lose it.)

### Usage sketch

    use ochart_adapters::adapter_for_venue;
    use ochart_core::Timeframe;
    use ochart_net::{CancelToken, HttpClient, WsMessage};

    fn stream_example() -> Result<(), Box<dyn std::error::Error>> {
        let adapter = adapter_for_venue("BINANCE").ok_or("binance adapter missing")?;
        let btc = adapter.canonical_symbol("BTCUSDT").ok_or("symbol missing")?;
        let series = btc.series_key(Timeframe::M1)?;
        let client = HttpClient::new();
        let cancel = CancelToken::new();

        // Run fetch_history on an I/O thread: it blocks on network I/O and rate-limit waits.
        let updates = adapter.fetch_history(&client, &series, 500, None, &cancel)?;
        let closed = updates
            .iter()
            .filter(|update| !update.is_forming())
            .count();
        println!("loaded {closed} closed bars");

        // Open the live stream and feed each text frame to handle_ws_message.
        let subscription = adapter.live_subscription(&series)?;
        let mut socket = subscription.open(15_000, &cancel)?;
        loop {
            match socket.read_message()? {
                WsMessage::Text(text) => {
                    for update in adapter.handle_ws_message(&series, &text)? {
                        // Forward closed updates and forming revisions to the series cache.
                        println!(
                            "live update forming={} series={}",
                            update.is_forming(),
                            update.series()
                        );
                    }
                }
                WsMessage::Close { .. } => break,
                _ => {}
            }
        }
        Ok(())
    }

The application owns the loop, reconnects, gap healing and the keepalive timer: while the
socket is idle it waits with `socket.read_message_timeout(remaining)` (an `Ok(None)` idle
expiry is not an error and never tears a partial frame) and sends `adapter.keepalive_message()`
every `subscription.keepalive_interval_ms` when both are present; any received traffic resets
the idle timer. On each reconnect it calls `fetch_history` for the bars that should have
closed while disconnected, retries that gap refetch with capped backoff if it fails, and
merges the result into the pane history without duplicates. tests/live_smoke.rs is a
complete worked example driving ochart-net directly.

Every adapter can also be constructed directly (BinanceAdapter::new() or
BinanceAdapter::with_endpoints(rest_base, ws_base) for a local mock server). The registry keeps
one Arc<dyn VenueAdapter> per venue; panes can hold their own Arc and one venue being blocked or
failing never affects another pane.

## 3. Venue matrix

| Venue | Canonical symbol examples | Native OChart timeframes | Derived timeframes | Depth / page notes | Documented keyless budget (2026-12-25) | Client budget |
| --- | --- | --- | --- | --- | --- | --- |
| Binance | BTCUSDT, ETHUSDT, ... | 1m, 5m, 15m, 30m, 1h, 4h, 1d | 1w from 1d | 1,000 bars/request, endTime paging; 10,000 base-bar budget (max 1,428 W1) | 6,000 weight/min/IP | 1 req/s, burst 5 |
| Bybit | BTCUSDT, ETHUSDT, ... (spot) | 1m, 5m, 15m, 30m, 1h, 4h, 1d | 1w from 1d | 1,000 bars/request, end paging; 10,000 base-bar budget (max 1,428 W1) | 600 req/5 s/IP | 4 req/s, burst 8 |
| OKX | BTC-USDT, ETH-USDT, ... | 1m, 5m, 15m, 30m, 1h, 4h, 1d (1Dutc) | 1w from 1d (1Dutc) | history-candles 300/request, after paging; 10,000 base-bar budget (max 1,428 W1) | history-candles 20 req/2 s (candles 40 req/2 s) | 2 req/s, burst 4 |
| Coinbase | BTC-USD, ETH-USD, ... | 1m, 5m, 15m, 30m, 1h, 1d | 4h from 1h; 1w from 1d | Advanced Trade 350/request with start/end; 10,000 base-bar budget (max 2,500 H4, 1,428 W1) | none claimed: REST limits not read in the snapshot (only 8 unauthenticated WS messages/s/IP with bursts to 20 are published) | 1.5 req/s, burst 3 (unpublished fallback) |
| Kraken | XBTUSD, ETHUSD, ... | 1m, 5m, 15m, 30m, 1h, 4h, 1d, 1w | none | 720 committed candles + current per request; no paging or end-time parameter; hard 720 closed-bar cap for every timeframe | call counter cap 15, decay 0.33/s (Starter) | 0.3 req/s, burst 4 |
| Hyperliquid | BTC, ETH, SOL, ... | 1m, 5m, 15m, 30m, 1h, 4h, 1d, 1w | none | most recent 5,000 candles per interval; hard 5,000-bar cap | 1,200 weight/min/IP for /info | 1 req/s, burst 3 |
| Deribit | BTC-PERPETUAL, ETH-PERPETUAL, ... | 1m, 5m, 15m, 30m, 1h | 4h, 1d, 1w from 1h | about 5,000 ticks/request; 20,000 base-bar budget (max 5,000 H4, 833 D1, 119 W1) | none claimed: credit-based per sub-account, tier-dependent limits not published in the snapshot | 1 req/s, burst 3 (unpublished fallback) |

Coinbase history and Deribit history use RateLimitBasis::UnpublishedFallback: their descriptors
report no documented venue figures (documented_requests/window/burst/rate return None) and only
the conservative self-imposed client budget. Binance, Bybit, OKX, Kraken and Hyperliquid use
RateLimitBasis::Published with the 2026-12-25 figures above.

Limits above 720 closed bars (Kraken) or 5,000 (Hyperliquid) and above the base-bar budgets are
rejected with explicit AdapterError messages; nothing is silently truncated. Kraken also refuses
to loop pagination (history_paginates() = false) and simply returns what its single OHLC response
contains at or before the requested cutoff.

### Multi-market instrument identity and endpoints (issue #96, endpoints checked 2026-12-30)

`CanonicalSymbol` and `SeriesKey::for_market` carry full instrument identity: venue, `MarketType`
(`Spot`, `Perpetual`, `Future`), canonical symbol, optional UTC `Expiry`, `ContractStyle`
(`Spot`, `Linear`, `Inverse`), `VolumeUnit` (`BaseAsset`, `QuoteAsset`, `Contracts`) and
optional `contract_size`. Every multi-market adapter overrides
`VenueAdapter::canonical_instrument(input, market_type, expiry)` so spot and perpetual tickers
with the same name resolve to distinct cache entries, streams, drawings and settings; legacy
`SeriesKey::new` remains spot-compatible on spot venues (and perpetual-compatible on
Hyperliquid). `plan_series`, `plan_trade_series` and `validate_live_series` reject expired dated
futures. Central normalisation helpers in `ochart-adapters/src/parse.rs` (`normalize_volume`,
`updates_from_base_for`, `volume_unit_label`, `volume_label`, `RawBar`, `BarStatus`) convert
venue-specific volume units to base asset before emitting `BarUpdate`s.

| Venue | Spot / Perp / Future identity examples | History & discovery endpoints | Live candle WS | Volume normalisation | Expiry / limits snapshot |
| --- | --- | --- | --- | --- | --- |
| Binance | `BTCUSDT` (Spot), `BTCUSDT` (Perp), `BTCUSDT_270326` (Future, `2027-03-26`), `BTCUSD_PERP` (Inverse Perp), `BTCUSD_270326` (Inverse Future) | `/api/v3/klines` + `/api/v3/exchangeInfo`; `/fapi/v1/klines` + `/fapi/v1/exchangeInfo`; `/dapi/v1/klines` + `/dapi/v1/exchangeInfo` | `wss://data-stream.binance.vision/ws/<sym>@kline_<i>` (spot); `wss://fstream.binance.com/market/ws/<sym>@kline_<i>` (USDⓈ-M); `wss://dstream.binance.com/ws/<sym>@kline_<i>` (COIN-M) | USDⓈ-M field 5 and COIN-M field 7 (WS `k.q`) are base asset; COIN-M `contractSize` 100 for BTC recorded in metadata | `deliveryDate` -> UTC `Expiry`; non-TRADING, expired and `TRADIFI_PERPETUAL` excluded; spot 6,000 / futures 2,400 request weight/min/IP (2026-12-30 docs) |
| Bybit | `BTCUSDT` (Spot), `BTCUSDT` (Linear Perp), `BTCUSDT-26MAR27` (Linear Future, `2027-03-26`), `BTCUSD` (Inverse Perp), `BTCUSD-26MAR27` (Inverse Future) | `/v5/market/kline?category={spot,linear,inverse}`; `/v5/market/instruments-info` paginated for all three categories | `wss://stream.bybit.com/v5/public/{spot,linear,inverse}` `kline.{interval}.{symbol}` with `confirm` | Spot/linear `volume` base coin; inverse `volume` quote USD so inverse `turnover` is used on REST and WS | `deliveryTime` -> UTC `Expiry` in `DDMMMYY` ticker suffix; non-Trading and expired excluded; 600 req/5 s/IP |
| OKX | `BTC-USDT` (Spot), `BTC-USDT-SWAP` (Linear Perp), `BTC-USD-SWAP` (Inverse Perp), `BTC-USD_UM-270129` (Linear Future), `BTC-USD-270129` (Inverse Future, `2027-01-29`) | `/api/v5/market/history-candles`; `/api/v5/public/instruments?instType={SPOT,SWAP,FUTURES}` | `wss://ws.okx.com:443/ws/v5/business` `candle{bar}` (port 8443 notice says migrate to 443) | Spot `vol`; derivatives `volCcy` (base currency quantity) with `vol` in contracts and `volCcyQuote` in quote; `ctVal`/`ctValCcy` metadata | `expTime` -> UTC `Expiry`; `state=live` only; `ctType` linear/inverse; history-candles 20 req/2 s (candles 40 req/2 s) |
| Coinbase | `BTC-USD` (Spot), `BIP-20DEC30-CDE` (CFM Perp), `BIT-29JAN27-CDE` (CFM Future, `2027-01-29`) | `/api/v3/brokerage/market/products/{id}/candles`; `/api/v3/brokerage/market/products?limit=250&product_type=FUTURE` cursor pagination | `wss://advanced-trade-ws.coinbase.com`: `candles` (5-minute buckets, 1 s updates) for M5 and `market_trades` for other intervals | CFM nano BTC `contract_size` `0.01` BTC; candle, WS candle and trade sizes normalised centrally through `contract_size` | CFM product ID carries expiry; Perp products carry a far settlement date and no dated expiry; no published REST limit (unpublished fallback client 1.5 req/s, burst 3); INTX retired 2026-10-01 and moved to a Deribit-powered gateway |
| Kraken | `XBTUSD` (Spot), `PF_XBTUSD` (Perp), `FF_XBTUSD_270326` (Flexible Future, `2027-03-26`) | Spot `/0/public/OHLC`; futures `futures.kraken.com/api/charts/v1/trade/{symbol}/{interval}` (up to 5,000); `/derivatives/api/v3/instruments` | Spot `wss://ws.kraken.com/v2` `ohlc`; derivatives `wss://uws.kraken.com/v2/public` with `asset_class: derivatives`, `channel: ohlc`, `interval` in minutes | Base asset on spot and futures charts | `lastTradingTime` -> UTC `Expiry` in `FF_*_YYMMDD`; legacy `wss://futures.kraken.com/ws/v1` deprecated, retires 2027-03-01; public REST has no rate cost (client 0.3 req/s, burst 4) |
| Hyperliquid | `BTC` (Perp), `@107` (Spot HYPE/USDC via `spotMeta`), `PURR/USDC` (canonical Spot); no Future | `POST /info {"type":"meta"}` and `{"type":"spotMeta"}`; `candleSnapshot` (5,000 max) | `wss://api.hyperliquid.xyz/ws` `candle` | Base asset via `updates_from_base_for` | No dated futures (`Future` identity rejected); 1,200 weight/min/IP for `/info` |
| Deribit | `BTC_USDC` (Spot, `kind=spot`), `BTC-PERPETUAL` (Perp), `BTC-1JAN27` (Future, `2027-01-01`) | `public/get_instruments` (`kind=spot` / `kind=future`), `public/get_tradingview_chart_data` with explicit `start_timestamp` + `end_timestamp` | `wss://www.deribit.com/ws/api/v2` `chart.trades.{instrument}.{resolution}` (no closed flag) | `volume` explicitly documented as base currency (`cost` is quote); `contract_size` and `instrument_type=reversed` (inverse) in instrument metadata | Instrument name carries UTC `Expiry`; options, combos, expired and Coinbase-routed spot excluded from discovery (Coinbase-routed spot has REST history only); credit-based tier-dependent limits not published (client 1 req/s, burst 3) |

Common `VenueAdapter::fetch_symbols` discovery now exposes all market types offered by each source (issue #118), including Binance spot/USDⓈ-M/COIN-M and Hyperliquid spotMeta spot + perps, so the symbol catalog and search carry full market identity.

Official endpoint and market-type details were checked **2026-12-30** (issue #96); the descriptor
`terms_snapshot_date` remains **2026-12-25** because no terms were re-read on 2026-12-30. No
real venue data is committed; deterministic tests use synthetic provider-shaped fixtures and
local mock servers, while `OCHART_LIVE_SMOKE=1` opt-in tests exercise these endpoints directly.
### Trade feeds and tick bars (issue #72)

| Venue | trade_history | Live trade stream | Trade history endpoint | Tick notes |
| --- | --- | --- | --- | --- |
| Binance | TimeRange 1,000 | WS `<symbol>@trade` (event e=trade: t/p/q/T/m; m=true -> Sell) | GET `/api/v3/aggTrades?symbol=&limit=&endTime=` | Backfill pages backwards with endTime; older tick bars available |
| Bybit | Recent 1,000 | WS `publicTrade.<SYMBOL>` (T/S/v/p/i) | GET `/v5/market/recent-trade?category=spot&symbol=&limit=` | Newest trades only, no end cursor |
| OKX | Recent 500 | WS channel `trades` on /ws/v5/public (arg.instId; tradeId/px/sz/side/ts) | GET `/api/v5/market/trades?instType=SPOT&instId=&limit=` | Newest trades only, no end cursor |
| Coinbase | Recent 100 | WS `market_trades` events (product_id/trade_id/price/size/time/side) | GET `/api/v3/brokerage/market/products/{id}/ticker?limit=` | Public market ticker snapshot, capped at 100 trades per response; OChart pages no older Coinbase trades |
| Kraken | Recent 1,000 | WS v2 `trade` channel (symbol/side/price/qty/trade_id/timestamp) | GET `/0/public/Trades?pair=&count=` | Newest trades only, no end cursor |
| Hyperliquid | StreamOnly | WS `trades` channel (coin/side/px/sz/time/tid) | none | Starts from first live trade; disconnected trades cannot be backfilled |
| Deribit | TimeRange 1,000 | WS `trades.<instrument>.100ms` notifications | GET `/api/v2/public/get_last_trades_by_instrument?instrument_name=&count=&end_timestamp=` | Backfill pages backwards with end_timestamp; older tick bars available |

Trade-history shapes follow the venues' public API documentation and are exercised by synthetic
payload fixtures, unit tests and local mock HTTP/WebSocket tests; all seven trade streams and the
six REST trade-history endpoints were also live-verified by the opt-in
`live_trade_smoke_all_venues` smoke on 2026-12-27 (counts/timings only; see
[docs/testing.md](testing.md) section 3.8). `fetch_trade_history` enforces the per-request cap and paging capability before sending,
filters defensively to trades at or before `end_time` and returns chronologically sorted,
deduplicated trades. Older tick pages are aligned by `ochart_data::build_aligned_tick_bars`, which
drops the leading `len % n` trades so every page chunk is a complete N-trade bar ending at the
existing oldest bar.

### Symbols and instrument discovery

The canonical symbol is the SeriesKey symbol. Every adapter keeps `default_symbols()` (six to
eight majors) as the offline fallback shown before or without discovery. `fetch_symbols()`
returns the complete tradable instrument list for the venue; discovery output is sorted by
canonical symbol, deduplicated and filtered through the adapter's own `canonical_symbol()`
mapping, so every listed symbol satisfies the discovery contract (tested for every fixture and
live symbol):

- `canonical_symbol(sym.symbol())` returns an equal `CanonicalSymbol`;
- `validate_series(sym.series_key(tf))` passes for all eight timeframes;
- `history_request(sym.series_key(M1), 1, None)` builds a valid request;
- `live_subscription(sym.series_key(M1))` builds a valid subscription.

Scope and live counts (2026-12-26, counts only; `OCHART_LIVE_SMOKE=1 cargo test -p
ochart-adapters --test live_smoke live_symbol_discovery_all_venues -- --ignored --nocapture`):

| Venue | Endpoint | Offered on 2026-12-26 | Filter / scope | Listed before | Listed after |
| --- | --- | ---: | --- | ---: | ---: |
| Binance | GET /api/v3/exchangeInfo (18.3 MB live; 24 MiB cap) | 3,776 symbols; 1,389 TRADING+spot; 1,206 quote-allowlisted | status=TRADING, isSpotTradingAllowed, quoteAsset in QUOTE_ASSETS (USDT, USDC, FDUSD, BUSD, TUSD, DAI, USD, BTC, ETH, BNB, EUR, TRY) | 8 | **1,200** |
| Bybit | GET /v5/market/instruments-info?category=spot&limit=1000 (+ nextPageCursor) | 489 spot Trading | status=Trading, quoteCoin in QUOTE_ASSETS (USDT, USDC, USD, BTC, ETH, EUR, DAI, BRZ, TRY); cursor pagination | 8 | **467** |
| OKX | GET /api/v5/public/instruments?instType=SPOT | 1,260 SPOT | state=live; no quote filter (the adapter accepts any BASE-QUOTE) | 8 | **1,260** |
| Coinbase | GET /api/v3/brokerage/market/products?limit=250 (+ cursor) | 905 products over 4 pages | status=online && !trading_disabled (899); no quote filter (quotes include USD, USDC, USDT, EUR, GBP, BTC, ETH, INR, ...) | 8 | **899** |
| Kraken | GET /0/public/AssetPairs | 1,441 pairs; 1,341 online | status=online, altname round-trips, wsname base/quote matches the canonical split (XBT/XDG legacy aliases accepted) | 8 | **1,240** |
| Hyperliquid | POST /info {"type":"meta"} | 235 perps (177 active) + 363 spot pairs | active perps (!isDelisted); spot excluded (see exclusions) | 8 | **177** |
| Deribit | GET /api/v2/public/get_instruments?currency=any&kind=future&expired=false | 238 futures (162 perpetual + 76 dated); BTC options 950 non-expired | kind=future, state=open, is_active; options excluded (see exclusions) | 6 | **238** |
| **Total** | | | | **54** | **5,481** |

Exclusions (from the live payloads above):

- **Binance:** of the 1,206 TRADING+spot symbols with an allowlisted quote, 4 have non-ASCII base
  assets (rejected by the canonical ASCII identifier rule) and 2 are quote-suffix ambiguous under
  the static quote list (`USDTUSD` → US/TUSD, `BNBUSD` → BN/BUSD), leaving 1,200.
- **Bybit:** 22 spot Trading symbols quote currencies outside the adapter quote allowlist
  (for example JPY) are not listed; non-Trading (PreLaunch, Delisted) instruments are skipped.
- **OKX:** all 1,260 live SPOT instruments round-trip; suspended/preopen instruments are skipped.
- **Coinbase:** 6 of 905 products are delisted or trading-disabled; the remaining 899 are listed
  with no quote filter.
- **Kraken:** 1,441 AssetPairs → 100 non-online (84 cancel_only, 16 post_only) excluded; of the
  1,341 online pairs, 31 BTC-quoted pairs (legacy XBT quote suffix outside the quote allowlist),
  55 other quote currencies outside scope (AUD, CAD, CHF, DAI, EURC, SOL, USD stablecoins, ...),
  11 altnames shorter than 5 characters and 4 pairs whose quote is a USD-suffixed stablecoin
  (PYUSD/AUSD/RLUSD) that would mis-split as USD are excluded, leaving 1,240. Legacy asset codes
  map to the current codes for canonical display and WS subscriptions: `XBT`→`BTC` (canonical
  and venue symbol stay the REST altname e.g. `XBTUSD`, display and WS symbol `BTC/USD`),
  `XDG`→`DOGE` (canonical/venue symbol `XDGUSD`, display and WS symbol `DOGE/USD`). The offline
  fallback Dogecoin row is `XDGUSD` (the pair altname; REST also accepts `DOGEUSD` as an alias)
  so its WS symbol `DOGE/USD` is accepted by Kraken. Kraken's WS v2 `ohlc` channel does not accept
  every REST pair (observed live: `AVAX/ETH`, `MATIC/ETH`, `XLM/ETH`, `NEAR/ETH`, `APT/ETH`,
  `SUI/ETH` are rejected at subscribe with an error frame while REST history works); listed
  symbols remain REST-tradable and the subscription request is valid, and error frames surface as
  a pane protocol issue.
- **Hyperliquid:** the 58 delisted perps are skipped (177 active). The 363 spot pairs from
  `spotMeta` are excluded: their API identifiers are opaque (`@1`, ...) with 528 tokens mapped by
  index, which the stateless canonical mapping cannot turn into a round-tripping human-readable
  symbol; only the active perps are listed.
- **Deribit:** options are excluded as a separate instrument class with thousands of expiring
  strikes (e.g. 950 non-expired BTC options alone on 2026-12-26); futures/perpetuals are listed
  (238, including 162 perpetuals). The old offline defaults `SOL-PERPETUAL`, `XRP-PERPETUAL`,
  `DOGE-PERPETUAL` and `ADA-PERPETUAL` do not exist at Deribit; the defaults are now
  `BTC-PERPETUAL`, `ETH-PERPETUAL`, `SOL_USDC-PERPETUAL`, `XRP_USDC-PERPETUAL`,
  `DOGE_USDC-PERPETUAL` and `ADA_USDC-PERPETUAL` (all verified in the live list).

Default lookup and generic venue-format symbols still work with '/', '-' and '_' separators
ignored, so BTC/USDT resolves to BTCUSDT on Binance/Bybit and to BTC-USDT on OKX/Coinbase:

- Binance/Bybit: alphanumeric, uppercased, quote split from known quote assets (USDT, USDC, USD, BTC, ...).
- OKX/Coinbase: BASE-QUOTE pairs (uppercase alphanumeric parts joined by '-'); display BASE/QUOTE.
- Kraken: alphanumeric pair (5-20 characters) split on the quote allowlist; display and WS
  symbol map XBT→BTC and XDG→DOGE (legacy XBT/USD rows are also accepted on incoming WS frames).
- Hyperliquid: coin name (for example BTC or kPEPE; case preserved for kPEPE); default entries
  carry display BTC-PERP and quote USD metadata.
- Deribit: instrument names with at least one '-' up to 48 characters (for example BTC-PERPETUAL,
  BTC_USDC-PERPETUAL, BTC-27MAR26), uppercased.

SeriesKey must use the exact canonical symbol and uppercase venue code (for example
BINANCE:BTCUSDT, OKX:BTC-USDT, COINBASE:BTC-USD, KRAKEN:XBTUSD, HYPERLIQUID:BTC,
DERIBIT:BTC-PERPETUAL). Non-canonical casing returns an explicit error from validate_series and
fetch_history.

**App symbol catalog and search** (`apps/ochart/src/symbol_catalog.rs`):

- `CanonicalSymbol` carries, besides venue/symbol/venue_symbol/display_name/base/quote, a
  human-readable **description** and a **market type** (`MarketType::{Spot, Perpetual, Future}`,
  short labels `Spot`, `Perp`, `Future`). Six wave-1 venues list only spot pairs (description
  `BASE / QUOTE`, e.g. `BTC / USDT` for Binance/Bybit/OKX, `BTC / USD` for Coinbase/Kraken);
  Hyperliquid universe names are perpetuals (`BTC Perpetual`); Deribit instrument names ending
  in `-PERPETUAL` are perpetuals and dated names such as `BTC-27MAR26` are futures
  (`BTC 27MAR26 Future`, `MarketType::Future`). Offline default tables carry the same
  metadata convention, and discovery still round-trips every listed symbol through
  `canonical_symbol`.
- Cache files are plain text **format v2**: header `ochart-symbol-cache\tv2\tVENUE\tfetched_at_ms`
  and one tab-separated line per symbol with symbol, venue symbol, display name, base, quote,
  market type id (`spot`/`perp`/`future`) and description. Legacy **v1** files (five fields:
  symbol, venue symbol, display, base, quote) still load; core identity fields are validated
  against the adapter's canonical mapping and metadata is taken from the adapter, so old files
  expose the same honest market types/descriptions. Unknown format versions, wrong field
  counts, bad market type ids, control characters, oversized files (>4 MiB) or >20,000 lines
  are corrupt: ignored, renamed to `.corrupt` and reported in the load warnings/recovery
  banner. Hidden `.symbols-<venue>.cache.tmp.*` leftovers from an interrupted atomic write are
  removed on startup and before the next save for that venue.
- **Startup prewarm:** the background pump ensures every live venue catalog on every tick:
  missing caches, idle catalogs and caches older than 24 h are refreshed without waiting for a
  venue to become visible, bounded to `MAX_SYMBOL_REFRESH_CONCURRENCY` = 3 simultaneous
  `ochart-symbols-<venue>` workers (remaining venues start as slots free). Fresh caches are
  never re-fetched on startup and failed venues are not hammered automatically; selecting the
  venue, the picker status row, search selection of that venue or `refresh_symbol_catalog`
  retries them. Visible live panes also ensure their own catalogs (`ensure_visible_symbol_catalogs`).
- Discovery runs on background `ochart-symbols-<venue>` worker threads (not on the UI thread;
  verified with the work-hook probe). Results are applied only for the current request
  generation; the worker writes the cache atomically on success. Failures keep the
  cached/default symbols searchable and show the error text plus a retry action in the symbol
  dropdown's status row and tooltip; the pane's live feed continues with defaults. Every venue's
  discovery scope/count is unchanged by the metadata cache: Binance exchangeInfo (24 MiB body
  cap, spot TRADING only), Bybit spot instruments with cursor paging (1,000/page, up to 32
  pages), OKX SPOT instruments (single response, 4 MiB cap), Coinbase products with cursor
  paging (250/page, up to 32 pages), Kraken AssetPairs (single response), Hyperliquid meta
  (POST, single response) and Deribit get_instruments kind=future (single response).
- Combined multi-source search (`SymbolCatalogStore::search_all`, consumed by the centred
  symbol search popup): rows from every venue (optionally filtered by source venue code and/or
  `MarketType`) are ranked together with exact matches first (symbol, display pair, base asset
  or description exact; separators `/`, `-`, `_` and spaces ignored, case-insensitive), then
  prefix matches, then substring matches over symbol, display pair, base asset and
  description. Within a tier rows order by ticker length, ticker alphabetically and venue
  code, so identical tickers from different venues stay adjacent but separate rows. An empty
  or whitespace-only query lists the full filtered catalog in venue-code then ticker order.
  There is no result cap in the popup; `CatalogRow` exposes venue, canonical symbol, ticker,
  description and market type. The store's `revision()` counter bumps on every applied
  cache/fetch or status change so the popup recomputes rows when catalogs update in the
  background.
- Top-bar dropdown ranking (unchanged `matches`): exact match (symbol, display or base;
  separators ignored) > prefix > contains; deterministic order by symbol length then
  alphabetically; results are capped at `SYMBOL_RESULT_LIMIT` = 30 plus one non-selectable
  status row showing the source (live/cached/default), symbol count, match total ("showing 30
  of N matches") or loading/error/retry state. Selecting the status row retries a failed catalog or forces a
  refresh. With an empty search the Symbol dropdown keeps the active pane symbol visible and
  selected even when it falls outside the first 30 ranked catalog entries (or is not in the
  catalog), trimming one ranked row so the status row stays visible. `Enter` in Symbol search
  selects the first ranked match for a non-empty query; an empty/whitespace query is a no-op
  that keeps the active symbol. A typed non-default symbol works once it is in the
  discovered/cached catalog. DEMO and imported datasets keep their fixed symbols; the
  watchlist stays demo-only.
- Venue switching keeps the current symbol when it is in the destination venue's
  discovered/cached catalog or its canonical defaults; otherwise it picks the destination's first
  canonical default.

### Server clock (source time)

Every venue adapter exposes a bounded server-clock helper for the chart countdown (consumed by
the chart UI task):

| Venue | Request | Parsed time |
| --- | --- | --- |
| Binance | GET /api/v3/time | `serverTime` (ms) |
| Bybit | GET /v5/market/time | `result.timeNano` (ns → ms), else `timeMicro`, else `timeSecond`, else top-level `time` (ms) |
| OKX | GET /api/v5/public/time | `data[0].ts` (ms string) |
| Coinbase | GET /api/v3/brokerage/time | `epochMillis`, else `epochSeconds` × 1000 |
| Kraken | GET /0/public/Time | `result.unixtime` (s → ms) |
| Hyperliquid | POST /info {"type":"time"} | HTTP 422 live; only HTTP 422 falls back to the HTTP `Date` header (whole-second resolution); a 2xx JSON body with `time`/`serverTime`/`result` (ms) is accepted; other non-2xx statuses and malformed 2xx bodies return errors |
| Deribit | GET /api/v2/public/get_time | `result` (ms) |

Usage (run on an I/O thread; requests have a 10 s timeout and 64 KiB response cap and do not
consume the history throttle):

    use ochart_adapters::adapter_for_venue;
    use ochart_net::{CancelToken, HttpClient};

    fn venue_clock() -> Result<i64, Box<dyn std::error::Error>> {
        let adapter = adapter_for_venue("BINANCE").ok_or("binance adapter missing")?;
        let client = HttpClient::new();
        let cancel = CancelToken::new();
        // One-call helper:
        let server_ms = adapter.fetch_server_time(&client, &cancel)?;
        // Or send/parse separately:
        if let Some(request) = adapter.server_time_request() {
            let response = client.send(&request, &cancel)?;
            let _same_ms = adapter.parse_server_time_response(&response)?;
        }
        Ok(server_ms)
    }

`fetch_server_time` returns UTC epoch milliseconds; compare it with the local clock to derive a
countdown offset (Hyperliquid is accurate to one second because of the Date header). Mock tests
cover all seven venues including the Hyperliquid 422 + Date-header path, rejection of other
failure statuses (for example 503 + Date) and malformed 2xx bodies with a Date header, and
error cases.

## 4. Venue payload notes and deviations

### Binance
- Discovery: GET /api/v3/exchangeInfo with a 24 MiB response cap (live payload is about
  18.3 MB) and 30 s timeout; filters status=TRADING, isSpotTradingAllowed and the quote
  allowlist. Server clock: GET /api/v3/time (`serverTime` ms).
- REST GET /api/v3/klines returns positional arrays [openTime, open, high, low, close, volume,
  closeTime, quoteVolume, trades, ...]. The array has no closed flag; for native timeframes
  fetch_history marks the bucket containing the cutoff as Forming. For W1 (aggregated from 1d)
  REST emits complete closed weeks only - no forming update - and the forming week is built
  from the kline_1d WebSocket stream. Pagination sets endTime to the cursor (earliest bar time
  minus one millisecond) and caps pages at 1,000 bars.
- WS raw stream /ws/{symbol_lower}@kline_{interval} needs no subscribe frame. k.x is true for a
  closed kline. While k.x is false the bar is Forming.
- Deviation: Binance native 1w candles open Monday 00:00 UTC, which does not match OChart's
  epoch-aligned (Thursday) weekly buckets. W1 is therefore declared Derived { base: D1 } and
  aggregated from 1d candles, both for REST history and for the WS stream (the subscription
  requests kline_1d and a per-series live aggregator closes W1 bars only when all seven daily
  bars are present).

### Bybit
- Discovery: GET /v5/market/instruments-info?category=spot&limit=1000 with `nextPageCursor`
  paging (percent-encoded cursor, repeated-cursor loop guard, 32-page cap); filters
  status=Trading and the quote allowlist. Server clock: GET /v5/market/time
  (timeNano/timeMicro/timeSecond/top-level time).
- REST GET /v5/market/kline?category=spot returns result.list rows
  [start, open, high, low, close, volume, turnover] newest first with retCode 0. The REST row
  has no confirm field: native timeframes derive Forming from the cutoff, while W1 (aggregated
  from D) emits complete closed weeks only from REST and its forming week comes from the
  kline.D WebSocket stream (live subscriptions request kline.D).
- WS public/spot: subscribe {"op":"subscribe","args":["kline.{interval}.{symbol}"]}; data[]
  entries carry confirm (true = closed, false = forming). Keepalive: send {"op":"ping"} at
  20 s; pong/ack frames return no updates.
- Deviation: native W candles open Monday UTC, so W1 is Derived from D (daily) for REST and WS.

### OKX
- Discovery: GET /api/v5/public/instruments?instType=SPOT; filters state=live. Server clock:
  GET /api/v5/public/time (`data[0].ts`).
- REST GET /api/v5/market/history-candles?instId=...&bar=...&limit=300 with after paging
  (records earlier than the requested ts) returns newest-first rows
  [ts, open, high, low, close, vol, volCcy, volCcyQuote, confirm] with confirm 1 = closed,
  0 = forming. The 300-row cap and 20 req/2 s history-candles budget are respected.
- Quirk/deviation: OKX's default 1D bar opens at 00:00 UTC+8 and its 1Wutc opens Monday UTC.
  The adapter requests 1Dutc for D1 (verified UTC midnight aligned) and derives W1 from 1Dutc
  for both REST and WS (live subscription uses candle1Dutc). 4H/1H are native UTC-aligned codes.
- WS business endpoint: subscribe {"op":"subscribe","args":[{"channel":"candle{bar}","instId":"..."}]}.
  Frames carry the same rows; confirm is mapped per row. Text "ping" keepalive every 25 s;
  server answers "pong" (ignored). Subscriptions are acknowledged with event=subscribe and errors
  with event=error (returned as AdapterError).

### Coinbase (Advanced Trade; Exchange candles not used)
- Discovery: GET /api/v3/brokerage/market/products?limit=250 with `pagination.next_cursor`
  paging (percent-encoded cursor, repeated-cursor loop guard, 128-page cap); filters
  status=online and !trading_disabled, no quote filter. When responses declare
  `product_type`, a second pass fetches CFM US derivatives with
  `product_type=FUTURE&limit=100` and follows its cursor; crypto/active products are kept
  (funding rate, display name and sentinel expiry distinguish "Perp" perpetuals from dated
  futures, which carry UTC `Expiry`), while non-crypto, disabled and expired dated contracts
  are excluded. Full instrument metadata (market type, expiry, linear style, contract volume
  unit and `contract_size`) is cached by discovery and enriched lazily from
  GET /api/v3/brokerage/market/products/{id} for direct product-ID input. Server clock: GET
  /api/v3/brokerage/time (`epochMillis` else `epochSeconds`).
- REST GET /api/v3/brokerage/market/products/{id}/candles?granularity=...&limit=... with start
  and end in Unix seconds returns candles [{start (seconds string), low, high, open, close,
  volume}] newest first with no closed flag. Mapping: ONE_MINUTE, FIVE_MINUTE, FIFTEEN_MINUTE,
  THIRTY_MINUTE, ONE_HOUR, ONE_DAY. H4 is Derived from ONE_HOUR and W1 from ONE_DAY. Up to 350
  candles per request; the 10,000 base-bar budget caps H4 at 2,500 and W1 at 1,428 bars.
- Live: Coinbase's WS candles channel offers native 5-minute buckets (1 s updates,
  {"type":"subscribe","product_ids":["..."],"channel":"candles"}), so M5 subscribes to
  `candles` for spot and CFM Perp/dated futures: a snapshot seeds the newest forming bucket
  and updates advance a rollover (Closed previous, Forming new). All other live timeframes
  subscribe to market_trades ({"type":"subscribe","product_ids":["..."],"channel":"market_trades"})
  and build OChart bars directly from public trades at the requested timeframe: open = first
  observed trade in the UTC bucket, high/low = observed extremes, close = last trade, volume =
  summed size; trade sizes are normalised centrally with `contract_size` so trade-derived
  bars, tick trades and REST/WS candles share the same base-asset volume unit. Trades in each
  message are ordered by RFC 3339 time and trade_id (snapshots and
  updates arrive newest first). A snapshot event replaces that series' trade-built bucket state
  with the trades from its newest bucket only (at most 500 trades per message are accepted),
  and a subscriptions-channel acknowledgement listing market_trades for the product resets the
  series state; reconnect snapshots therefore never add overlapping trade sizes to an existing
  bucket (an acknowledgement for another product leaves the state untouched). Multiple trade
  updates within one message are coalesced into one Forming update; advancing to a new bucket
  emits Closed(previous) then Forming(new); stale trades in older buckets are ignored.
- Documented limitation: bars built from trades are derived data. A forming bar opened from
  mid-bucket starts at the first observed trade, and the Closed bar emitted on rollover can be
  partial if the subscription began mid-bucket; after a mid-bucket reconnect, the snapshot
  resets the bucket to only the trades observed in that snapshot and subsequent updates. The
  app can replace partial closed bars with REST history. REST history for H4/W1 emits complete
  closed buckets only (Advanced Trade has no forming flag), so forming H4/W1 comes from the
  live trade stream.

### Kraken
- Discovery: GET /0/public/AssetPairs; filters status=online and accepts a pair only when the
  altname round-trips through `canonical_symbol()` and the wsname base/quote matches the
  canonical split (legacy XBT/XDG codes accepted). Server clock: GET /0/public/Time
  (`result.unixtime` seconds).
- REST GET /0/public/OHLC?pair=...&interval=... returns rows [time (seconds), open, high, low,
  close, vwap, volume, count] ascending under a pair key such as XXBTZUSD, plus "last". The final
  row is the current forming candle, which is why parse_history marks the last row Forming.
  There are no limit or end-time parameters: Kraken returns up to 720 committed candles plus the
  current one. fetch_history caps requests at 720 and sets history_paginates() = false; when an
  end_time in the past is requested, rows after the cutoff are dropped and the bucket containing
  the cutoff is reclassified as Forming. The limiter runs at 0.3 req/s with burst 4.
- Quirk: Kraken interval 10080 (weekly) opens Thursday 00:00 UTC (verified live: ticks are exact
  multiples of 7 days from the epoch), so W1 is Native and satisfies the OChart alignment check.
- WS v2 ohlc: subscribe {"method":"subscribe","params":{"channel":"ohlc","symbol":["BTC/USD"],
  "interval":60}} with interval in minutes. The REST pair is XBTUSD while the WS symbol is
  BTC/USD (legacy XBT/USD is accepted in incoming rows). Snapshot messages list closed candles
  followed by the current candle; updates only describe the current candle (the data timestamp
  field is the interval end, so it cannot flag closure). The adapter tracks rollover: the next
  adjacent interval closes the previous one, and a jump over an interval drops the partially
  observed candle instead of closing it. Repeated snapshots do not re-emit closed bars.
  Heartbeat, status, subscribe acks and pong frames return no updates; errors return
  AdapterError. Keepalive {"method":"ping"} at 30 s.

### Hyperliquid
- Discovery: POST /info {"type":"meta"} lists active perps (!isDelisted); spotMeta pairs are
  excluded. Server clock: POST /info {"type":"time"} (HTTP 422 live); only HTTP 422 falls back
  to the HTTP `Date` header (whole-second resolution). 2xx responses parse a JSON
  `time`/`serverTime`/`result` millisecond value; other non-2xx statuses and
  malformed/unusable 2xx bodies return adapter errors even with a Date header.
- REST POST /info with {"type":"candleSnapshot","req":{"coin","interval","startTime","endTime"}}
  returns ascending candle objects {t, T, s, i, o, h, l, c, v, n} with string OHLCV values. Only
  the most recent 5,000 candles per interval are available. fetch_history caps all timeframes at
  5,000 bars and builds windows from endTime and a count-derived startTime: the endpoint returns
  whole candles overlapping the range and at most the latest 5,000, so pagination can issue a
  second call when the cap trims the oldest bucket. Parse validates s and i against the request.
- All eight OChart timeframes are native: 1m, 5m, 15m, 30m, 1h, 4h, 1d and 1w. Live probes showed
  1d opening at 00:00 UTC and 1w ticks at Thursday 00:00 UTC (exact epoch-week multiples), so
  both align with OChart buckets.
- WS: subscribe {"method":"subscribe","subscription":{"type":"candle","coin":"...","interval":"..."}};
  subscriptionResponse frames are ignored, channel "error" frames return AdapterError. Candle
  frames carry the same object with no closed flag. The adapter tracks rollover: same bucket
  refines Forming, the next adjacent bucket emits Closed(previous) + Forming(new), and a gap
  drops the previous partially observed bucket. Keepalive {"method":"ping"} at 50 s.

### Deribit
- Discovery: GET /api/v2/public/get_instruments?currency=any&kind=future&expired=false; filters
  kind=future, state=open and is_active (perpetuals + dated futures, options excluded). Server
  clock: GET /api/v2/public/get_time (`result` ms).
- REST GET /api/v2/public/get_tradingview_chart_data?instrument_name=...&resolution=...&
  start_timestamp=...&end_timestamp=... returns parallel arrays ticks, open, high, low, close,
  volume (ms timestamps, numeric values) including the bucket containing end_timestamp. One
  response carries about 5,000 candles; pagination windows are at most 5,000 base (60-minute)
  candles. JSON-RPC error objects become AdapterError. A 20,000 base-bar budget yields caps of
  20,000 for M1..H1, 5,000 for H4, 833 for D1 and 119 for W1.
- Deviation: Deribit's native 1D candles open at 08:00 UTC (observed live: ticks offset by 8
  hours from UTC midnight) and are therefore not usable as UTC-day bars. H4, D1 and W1 are
  Derived from native 60-minute candles for REST and WS. M1/M5/M15/M30/H1 are native.
- WS JSON-RPC: public/subscribe {"channels":["chart.trades.{instrument}.{resolution}"]} (the
  adapter requests resolution 60 for H4/D1/W1). Subscription frames carry data {tick (bucket
  open ms), open, high, low, close, volume, cost}; subscribe acks, public/ping results and
  heartbeat methods return no updates, RPC errors return AdapterError. No closed flag exists, so
  the adapter watches tick rollover (same bucket refines Forming, adjacent bucket emits
  Closed(base) + Forming(base), gaps drop the partial bucket). Derived H4/D1/W1 live bars are
  aggregated from that H1 rollover stream. Deribit also publishes a public/ping keepalive
  (30 s).
- Documented limitation: without a REST seed, the first forming derived D1/H4/W1 bar after
  connecting aggregates only the H1 candles observed since subscribing; a closed derived bar is
  emitted once every base hour in its UTC bucket has been observed. Deribit REST history for
  derived timeframes returns complete closed buckets only; forming target bars for REST-derived
  fetch_history come from the cutoff classification only when the venue payload produced a
  forming update.

## 5. Safety, limits and errors

- Payload caps: history bodies are capped at 4 MiB (MAX_HISTORY_BODY_BYTES) and WS messages at
  1 MiB (MAX_LIVE_MESSAGE_BYTES); requests set the ochart-net response cap to the same 4 MiB,
  a 20 s timeout and at most 2 redirects. Instrument-list requests use a 30 s timeout, at most
  2 redirects and an explicit response cap (24 MiB MAX_SYMBOLS_BODY_BYTES for Binance
  exchangeInfo, 4 MiB MAX_SYMBOLS_PAGE_BYTES per page for the other venues; bodies above the
  cap are rejected). Symbol discovery is throttled through the adapter request limiter,
  honours cancellation before each request/page, caps pagination at MAX_SYMBOL_PAGES = 32 pages
  with a repeated-cursor guard and caps accepted symbols at MAX_SYMBOLS = 20,000. Server-clock
  requests use a 10 s timeout and 64 KiB cap (MAX_SERVER_TIME_BODY_BYTES).
- All JSON is parsed through serde_json Value with explicit field checks; non-finite numbers,
  negative volume, inconsistent OHLC ranges, missing fields, wrong types, unknown candle
  confirm values, mismatched OKX/Deribit arrays and venue error payloads return AdapterError.
  No unwrap/expect/panic on external input paths; no unsafe code (#![forbid(unsafe_code)]).
- fetch_history failures (DNS/connect/TLS/timeout/cancel/oversize, non-2xx HTTP statuses,
  malformed payloads) are surfaced as AdapterError messages containing the venue id and context.
  It performs no automatic retries; the caller can retry with ochart-net RetryPolicy on its
  I/O thread, and should not call fetch_history on the UI thread because blocking sends and
  rate-limiter waits block the calling thread.
- History pagination is bounded by MAX_FETCH_PAGES = 128.
- No telemetry, no logging of payloads or secrets, no credential handling; all endpoints are
  keyless public URLs and with_endpoints only accepts http/https and ws/wss URLs.

## 6. Fixtures and tests

Synthetic provider-shaped fixtures live in fixtures/providers/<venue>/ (history.json,
ws_kline.json, ws_trade.json, trade_history.json for the six history venues, symbols.json and,
for the cursor-paginated Bybit and Coinbase venues, symbols_page2.json) and are documented in
fixtures/providers/README.md. They are not recorded venue data.

Deterministic tests (part of cargo xtask check):

- Unit tests (86): per-venue fixture parsing (history + WS form/closing), malformed/empty/
  wrong-symbol/wrong-interval/oversize payloads, venue error frames, symbol mapping/search and
  canonical validation, native vs derived interval mappings, request URL construction and caps,
  weekly aggregation from daily/hourly candles, live rollover/gap/stale behaviour, derived live
  aggregation (including Coinbase trade-built bars and Deribit H1 to D1), Coinbase reconnect
  snapshot/subscription-ack reset without double-counting, descriptor metadata for all seven
  venues, rate-limit specs (published budgets and explicit unpublished fallbacks), registry
  construction, isolation of a failing adapter registration, and the discovery helpers
  (percent-encoding, HTTP Date parsing, optional integer parsing).
- Mock HTTP integration tests (tests/mock_http.rs, 6 tests): real ochart-net HttpClient talking
  to a local loopback mock server for all seven venues (fetch_history limit/cutoff/forming),
  two-page pagination for six venues (Kraken is single-shot and tested for its cutoff and cap),
  derived history through the mock for Deribit D1 and Coinbase H4, and error paths (HTTP 429,
  venue error code, malformed JSON, oversize response, refused connection, pre-cancelled
  request, zero/over-cap limits).
- Mock WS integration tests (tests/mock_ws.rs, 8 tests): real ochart-net WebSocket client with
  LiveSubscription::open and local mock servers for all seven venues, asserting path, subscribe
  frames, forming/closed updates and rollover for stateful venues, plus a refused-connect error
  path.
- Trade-feed tests (unit tests in each venue module plus tests/trade_feeds.rs, 2 mock HTTP tests):
  trade subscriptions and subscribe frames, WS trade fixture parsing (symbols, sides, ids, prices,
  quantities, timestamps) and ignored/error frames for all seven venues; trade-history fixture
  parsing; request URLs, limits and end-time cursors; generic fetch sorting, deduplication,
  limit/cutoff behaviour, recent-only paging rejection, stream-only Hyperliquid honesty,
  tick-only enforcement and HTTP error handling; descriptor capability table and tick series
  validation (including invalid bar sizes 0 and 1,000,001).
- Symbol discovery and server-clock integration tests (tests/symbols.rs, 8 tests): every venue's
  instrument-list fixture fetched through the mock server with exact expected symbol lists and
  the full discovery contract asserted for every listed symbol (round-trip canonical mapping,
  all eight timeframes validate, history request and live subscription build); Binance request
  cap > 16 MiB and Hyperliquid meta POST body; Bybit and Coinbase cursor pagination with
  percent-encoded cursors and single-page parse; repeated-cursor loop guard, malformed page 2,
  non-2xx page and pre-cancelled fetch; malformed/oversize symbol payloads for all venues;
  default trait methods report unsupported; server time parsed for all seven venues (including
  Hyperliquid HTTP 422 + Date header and a 2xx JSON body); server-time error paths (status,
  malformed JSON, missing field, non-positive value, venue error payloads, missing Date header,
  non-422 status with Date header, malformed 2xx body with Date header, pre-cancelled).

Run them with:

    cargo test -p ochart-adapters --locked

## 7. Opt-in live smoke tests

The ignored tests in tests/live_smoke.rs run only when OCHART_LIVE_SMOKE=1. Each performs one
small keyless REST fetch (M1 limit 3 plus W1 limit 2) and opens the real WebSocket stream,
validating bar alignment (including OChart epoch-week alignment for W1) and at least one parsed
live update. `live_market_matrix_all_venues` extends this to every working cell of the #96
source x market-type matrix using full-identity `SeriesKey::for_market` via
`canonical_instrument`; thinly traded dated contracts and Coinbase-routed Deribit spot can stay
idle during the bounded WS window and are reported honestly as IDLE while their REST history and
subscription still pass. They never print prices and never write venue data into the repository.

    $env:CARGO_HOME="<cargo-home>"; $env:Path="<tools-bin>;$env:Path"
    $env:OCHART_LIVE_SMOKE="1"
    cargo test -p ochart-adapters --test live_smoke -- --ignored --nocapture --test-threads=1

Results recorded on 2026-12-25 (UTC session, about 16:00-16:05 UTC; local date 2026-12-26):

| Venue | REST M1 (requested closed=3) | REST W1 (requested closed=2) | WS messages read | Parsed live updates | Result |
| --- | --- | --- | --- | --- | --- |
| Binance | closed=3, forming=1 | closed=2 | 1 | 1 | passed |
| Bybit | closed=3, forming=1 | closed=2 | 2 (ack + snapshot) | 1 | passed |
| OKX | closed=3, forming=1 | closed=2 | 1 | 1 | passed |
| Coinbase | closed=3, forming=1 | closed=2 | 1 (market_trades snapshot) | 1 | passed |
| Kraken | closed=3, forming=1 | closed=2 | 3 (status/subscribe/ohlc snapshot) | 10 | passed |
| Hyperliquid | closed=3, forming=1 | closed=2 | 2 (ack + candle) | 1 | passed |
| Deribit | closed=3, forming=1 | closed=2 | 2 (ack + chart.trades) | 1 | passed |

Command result: 7 passed; 0 failed; 0 ignored; finished in 15.33s. Only aggregate counts are
recorded here; no venue payloads or prices are committed.

**Trade-feed smoke (issue #72):** `live_trade_smoke_all_venues` (ignored by default) validates a
10T tick series for every venue, fetches one trade-history page where a REST endpoint exists
(Hyperliquid is stream-only and skipped for history), opens the real trade WebSocket and parses at
least one live trade (idle read timeouts continue; 20 s per-venue deadline, 200-message bound).
It prints counts and timings only. A live run on 2026-12-27 passed across all seven venues
(two consecutive full runs); the latest run recorded history trades / WS text messages / live
trades / elapsed ms as Binance 50/1/1/273, Bybit 49/2/1/2155, OKX 50/2/1/5341,
Coinbase 50/1/100/284, Kraken 50/8/1/4878, Hyperliquid 0/2/30/97, Deribit 48/2/1/2111 (see
[docs/testing.md](testing.md) section 3.8). Only counts and timings are recorded; no venue prices,
payloads or files are stored:

    cargo test -p ochart-adapters --test live_smoke live_trade_smoke_all_venues -- --ignored --nocapture

Results recorded on 2026-12-26 (instrument discovery + server clock, about 08:30 UTC; single
run with --test-threads=1):

| Venue | Listed symbols | Defaults | fetch_ms | Server time skew (ms) | Non-default symbol loaded (M1 closed/updates) | Result |
| --- | ---: | ---: | ---: | ---: | --- | --- |
| Binance | 1,200 | 8 | 3,361 | +5,736 | PEPEUSDT 3/4 | passed |
| Bybit | 467 | 8 | 401 | +6,467 | PEPEUSDT 3/4 | passed |
| OKX | 1,260 | 8 | 1,012 | +8,161 | PEPE-USDT 3/4 | passed |
| Coinbase | 899 | 8 | 2,108 | +10,983 | PEPE-USD 1/1 | passed |
| Kraken | 1,240 | 8 | 901 | +13,574 | PEPEUSD 3/4 | passed |
| Hyperliquid | 177 | 8 | 264 | +14,574 | kPEPE 3/3 | passed |
| Deribit | 238 | 6 | 707 | +15,859 | BTC_USDC-PERPETUAL 3/4 | passed |

`live_symbol_discovery_all_venues` verifies the discovery contract for every returned symbol
(round-trip, all eight timeframes validate, history request, live subscription), that every
default symbol is in the live list, that `fetch_server_time` is within 2 minutes of the local
clock, and that a non-default symbol loads M1 candles. Command result: 8 passed; 0 failed;
0 ignored; finished in 26.81s. Only aggregate counts and timings are recorded; skew is measured
after each venue's discovery and history calls, so it includes the elapsed test time. Coinbase
and Hyperliquid closed counts are 1 and 3 because of the live minute boundary at request time;
the check requires at least one closed bar.

## 8. Deviations, limitations and follow-ups

0. **Tick feeds (issue #72):** tick timeframes are available only on live wave-1 venue panes;
   DEMO, DATASET and placeholder sources have no trade feed and keep tick menu entries disabled.
   Bybit, OKX (500/request), Coinbase (public market ticker snapshot, capped at 100 trades per
   response) and Kraken are used as recent-trade snapshots without older paging in OChart, so
   older tick bars cannot be paged on those four venues and the pane reports that honestly;
   Hyperliquid has no public REST trade history and reports every reconnect gap as unrecoverable
   instead of faking a backfill. Trade-history shapes and trade streams were implemented from the
   public API docs and synthetic fixtures, and live-smoke verified across all seven venues on
   2026-12-27 (counts/timings only; docs/testing.md section 3.8); live smoke caught Coinbase's
   documented `/trades` path returning HTTP 404 (corrected to the public `/ticker` snapshot
   endpoint, capped at 100) and Kraken's fractional-second REST trade timestamps. Binance backfill uses aggregate
   trades (namespaced ids `a:<aggTradeId>`, fields p/q/T/m) while the live stream uses individual
   `@trade` events (namespaced ids `t:<tradeId>`). The tick builder checks both the venue id and
   the canonical `(time, price, quantity, side)` fingerprint for every trade, so single-fill
   aggregate rows overlapping live fills (initial-open and reconnect refetches) are removed even
   though `a` and `t` are unrelated id namespaces; two genuinely identical fills are treated
   as one. A multi-fill aggregate trade (one `a` row summarising several fills) still cannot
   match individual `@trade` rows by fingerprint, so bars straddling the snapshot/reconnect
   boundary can group fills differently from the live stream. Reconnect refetches run behind a
   `TickGapStarted` barrier: post-reconnect live trades are buffered and merged with the
   refetched trades in one chronologically sorted, deduplicated batch.
1. **Weekly alignment:** Binance, Bybit, OKX, Coinbase and Deribit weekly bars are derived from
   daily or hourly UTC candles to satisfy OChart's epoch-aligned (Thursday 00:00 UTC) W1 buckets
   instead of using native Monday-based weeks. Kraken 10080-minute and Hyperliquid 1w candles
   matched the epoch-week grid in live probes and stay native.
2. **Deribit D1:** native 1D opens at 08:00 UTC, so D1 is derived from 60-minute candles; expect
   more REST rows per D1 bar (24 base bars) and live D1 forming only after the first observed
   hour following subscription.
3. **Coinbase candles vs trades:** M5 uses the native 5-minute WS `candles` channel; all other
   live Coinbase timeframes are trade-derived (see section 4). A candles or market_trades snapshot
   replaces the exact series' bucket state and a subscriptions acknowledgement for the product
   resets only that series, so reconnect snapshots never double-count overlapping candles or
   trades; trade-built bars can still be partial (a forming bar after a mid-bucket connect and the
   closed bar on rollover include only trades observed since the snapshot/subscribe) and the app
   may reconcile with REST history. REST-derived H4/W1 provide complete closed buckets only.
   CFM derivative candle and trade volume is reported in contracts and normalised centrally via
   `contract_size` into base-asset units across REST, WS candles and trade-derived bars.
4. **Derived REST forming:** REST history for derived timeframes carries no forming flag unless
   the base payload does (OKX daily confirm=0). Binance/Bybit W1 aggregated from flagless
   daily candles, Deribit H4/D1/W1 and Coinbase H4/W1 emit closed bars only from REST;
   forming target bars come from the live stream (OKX W1 can include a forming week from
   confirm=0 daily bars).
5. **Stateful live rollover:** Kraken, Hyperliquid and Deribit WS payloads have no closed flag.
   Buckets are closed only when the next adjacent bucket starts; jumps drop the partially
   observed bucket. The app refetches REST history on every reconnect (and on the first socket
   open when a bar should already have closed since the initial history fetch) and merges it
   with `merge_history(KeepExisting)`, so bars closed during an outage are restored without
   duplicates or rewrites.
6. **Unpublished limits:** Coinbase REST and Deribit credit limits were not published in the
   2026-12-25 snapshot. Their history specs use RateLimitSpec::unpublished
   (RateLimitBasis::UnpublishedFallback): documented_requests/window/burst/rate getters return
   None, no request/window/burst figures are synthesized, within_documented_limits() is false
   and only the conservative self-imposed client budget is carried. Kraken/Coinbase/Deribit
   limits and all venue terms must be re-checked before any release (they restrict
   redistribution and third-party display).
7. **No retries in adapters:** fetch_history surfaces transport/HTTP errors; retry/backoff is
   left to the caller (ochart-net RetryPolicy) so rate budgets and cancellation stay explicit.
8. **Live smoke coverage:** the recorded run covers REST M1, REST W1 and live WS M1 for all
   seven venues. H4/D1 WS aggregation, stateful rollover across a real bucket boundary and
   derived W1 live streams are covered by unit and mock-server tests, not by the opt-in live
   run.
9. **Workspace lockfile:** adding ochart-data, ochart-net and serde_json to ochart-adapters
   updates Cargo.lock dependency edges only; package versions are unchanged.
10. **Placeholder:** PlaceholderAdapter remains an ochart-sdk DataAdapter outside the venue
    registry; no workspace-root docs, index.md or CHANGELOG were edited by this workstream.
11. **Discovery scope:** listed symbols are the REST-tradable instruments inside each adapter's
    documented scope (section 3): non-trading/expired/delisted instruments, non-ASCII Binance
    bases, quote-suffix-ambiguous Binance symbols, out-of-allowlist quotes, Kraken pairs outside
    the quote/altname/wsname rules, Hyperliquid spot pairs and Deribit options are excluded.
    Kraken's WS v2 ohlc channel rejects some REST-listed pairs at subscribe (section 3); REST
    history still works for them.
12. **Hyperliquid server clock:** POST /info {"type":"time"} answers HTTP 422 live, so only
    that expected status falls back to the HTTP Date header (whole-second resolution) as its
    live clock source; other non-2xx statuses and malformed/unusable 2xx bodies return adapter
    errors even when a Date header is present. The countdown should treat Hyperliquid time as
    ±1 s.
13. **Symbol catalog cache (v2, 24 h TTL):** the app writes `symbols-<venue>.cache` plain-text
    files into the workspace directory (not part of the workspace document or export) with a
    `ochart-symbol-cache\tv2\tVENUE\tfetched_at_ms` header and seven tab-separated fields per
    line (symbol, venue symbol, display name, base, quote, market type id, description). Legacy
    v1 five-field files load and get metadata from the adapter; any malformed, unknown-version
    or oversized (>4 MiB) cache is renamed `.corrupt` and reported in the recovery notice.
    Hidden `.symbols-<venue>.cache.tmp.*` leftovers from interrupted writes are cleaned on
    startup and before the next save for that venue. Startup prewarm fetches missing/stale
    catalogs for every venue with bounded concurrency (3 workers); workers are tracked
    separately from the pane job counter, and DEMO/dataset panes never fetch or appear in the
    live catalog popup. The watchlist stays demo-only.
14. **Result cap:** the top-bar Symbol dropdown caps results at 30 + 1 status row (31 rows
    of 28 DIP fit the 900 DIP reference window so totals/status stay visible; taller or shorter
    windows still scroll the dropdown). The centred symbol search popup is uncapped: it is a
    virtualized list over every cached row of all sources, narrowed only by the query and the
    source/market filters.

## 11. P3 interval catalogue, derived timeframes and trade-bar capability (issue #126)

`Timeframe` now covers seconds (`1s..45s`), minutes (`1m..45m`), hours (`1h..4h`),
days-and-longer (`1D, 1W, 1M, 3M, 6M, 12M`), ticks (`1T..1000T`), ranges (`1R..1000R`) and
validated custom `<N>s`, `<N>m`, `<N>h`, `<N>D`, `<N>T`, `<N>R` intervals (see
[docs/data-format.md](data-format.md) section 5). Every venue descriptor keeps its eight
explicitly mapped legacy timeframes in `intervals()` / `interval()` for storage and cache
compatibility, and exposes honest capability for every extended interval:

- `VenueDescriptor::derived_interval(timeframe)` returns a deterministic
  `IntervalSupport` with `IntervalMode::Derived { base }` pointing at the venue's finest
  native mapped candle base for any other time timeframe, choosing the coarsest native base
  whose duration divides the target to maximize reachable history (for example `2m` from `1m`,
  `45m` from `15m`, `2h` from `1h`, `3M`/`6M`/`12M` from `1d` where the venue serves daily
  candles; venues without native daily candles derive months from their coarsest native base
  and report a short cap honestly). `VenueAdapter::validate_series` and `history_cap_for`
  use this mapping; OHLCV is aggregated only from complete source buckets with no invented bars.
- `VenueDescriptor::extended_interval_source(timeframe)` reports `ExtendedIntervalSource::Candle
  { base }`, `Trades` (tick, range or second interval from raw trades) or `Unsupported`.
  The UI can disable unsupported intervals with an explicit reason and show the trade-history
  coverage note (`trade_history_note()`) for trade-derived ones.
- `TradeHistorySupport::supports_tick_bars`, `supports_range_bars`, `supports_second_bars`,
  `supports_history`, `paginates` and `max_trades` describe honestly what is reachable:
  Binance and Deribit page time-ranged trade history (`TimeRange`), Bybit, OKX, Kraken and
  Coinbase serve recent trades only (`Recent`, no older paging), Hyperliquid is stream-only
  (`StreamOnly`, no REST backfill), and `None` means no trade feed. No venue claims a native
  second-candle or range-bar REST endpoint without one; those intervals are derived from raw
  trades only within the declared coverage.
- Range bars (`nR`) require the symbol's minimum tick size plus raw trades; `ochart-data::range`
  builds them deterministically with the same dedupe and late-drop rules as tick bars. History
  limits in `TradeHistorySupport` apply to range and second bars too: older bars are never
  invented, interpolated or backfilled from candles.
- Exchange session alignment is wired through `VenueDescriptor::session_calendar()` and
  `VenueAdapter::session_calendar()` into `parse_history`, `fetch_history`, `LiveAggregator`
  and `aggregate_batch` using `ochart_core::SessionCalendar` and
  `ochart_data::try_aggregate_with_forming_and_session`. Wave-1 crypto venues now align
  D/W/M boundaries to their observed exchange sessions (see section 12) instead of naive
  epoch multiples; stored timestamps remain UTC epoch ms.
- `max_history_bars` resolves both explicit and `derived_interval` mappings, so custom
  candle-derived intervals (for example `2h` from Coinbase `ONE_HOUR`) receive their real
  base-bar budget instead of 0.

## 12. P3-B session rules, native intervals and OHLCV accuracy (issue #129)

**Observed 2026-12-31** from official exchange docs and small keyless REST probes (open-time weekday/minute and instrument tick rules; no venue payload or price data committed, ADR 0004):

| Venue | Session calendar (`SessionCalendar`) | Derived W1 open | Native daily/weekly codes | `FOUR_HOUR` / native 4h |
|---|---|---|---|---|
| Binance | `SessionCalendar::utc()` (UTC 00:00, Monday week) | Monday 00:00 UTC | `1d`, `1w` | `4h` native |
| Bybit | `SessionCalendar::utc()` | Monday 00:00 UTC | `D`, `W` | `240` native |
| OKX | `SessionCalendar::utc()` | Monday 00:00 UTC | `1Dutc`, `1Wutc` | `4H` native |
| Coinbase | `SessionCalendar::utc()` | Monday 00:00 UTC (from `ONE_DAY`) | `ONE_DAY` (no native weekly) | **`FOUR_HOUR` native** (was derived from `ONE_HOUR`) |
| Deribit | `SessionCalendar::new("UTC", 480, Weekday::Monday)` | Monday 08:00 UTC | `1` (H1 base); native `1D` / `720` / `360` open 08:00 UTC | derived from `60` |
| Kraken | `SessionCalendar::new("UTC", 0, Weekday::Thursday)` | Thursday 00:00 UTC | `1440`, `10080` | `240` native |
| Hyperliquid | `SessionCalendar::new("UTC", 0, Weekday::Thursday)` | Thursday 00:00 UTC | `1d`, `1w` | `4h` native |

Adapters set the calendar on their descriptor builder and pass it to session-aware parsing, history bucket validation and live aggregation. Coinbase H4 now uses the observed native `FOUR_HOUR` granularity; `max_history_bars` supports custom derived intervals via `derived_interval`. Exact native interval lists, minimum-tick metadata sources and honest trade-history gaps are in [docs/data-sources.md](data-sources.md) section 3.

### Opt-in live accuracy harness

`crates/ochart-adapters/tests/ohlcv_accuracy.rs` is ignored by default and runs only with `OCHART_LIVE_SMOKE=1`:

```powershell
$env:OCHART_LIVE_SMOKE = "1"
cargo test -p ochart-adapters --test ohlcv_accuracy --locked -- --ignored --nocapture --test-threads=1
```

Three tests: `live_ohlcv_accuracy_all_venues` aggregates M1 candles into `5m/15m/1h/4h` with the venue session calendar and compares OHLCV against the exchange's own native candles for the same symbol and market type within `2 * min_tick`, plus checks D1/W1 session alignment; `live_tick_range_consistency_all_venues` builds `10T` and `10R` bars from raw trades and checks exact counts, threshold and batch/incremental agreement; `live_forming_bar_consistency_all_venues` checks REST vs WebSocket forming-bar alignment. All output is counts, mismatches and timings only (no prices, payloads or files). Real observed results are recorded in [docs/testing.md](testing.md) section 3.10, including the Deribit dated-future higher-resolution candle discrepancy.

**Honest limits:** exchanges publish no native tick or range candles, so `nT`/`nR` accuracy is verified against raw trades and the threshold rule, not against an exchange tick/range candle. Kraken Futures has no public REST trade history and Hyperliquid is stream-only, so their tick/range REST backfill cannot be checked (`TICK RANGE SKIP`). `nR` requires the correct symbol minimum tick; Hyperliquid's effective tick is dynamic (5 significant figures plus `6 - szDecimals` decimals for perps) and is not a fixed constant.
