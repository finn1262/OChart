# OChart Data Sources - Keyless-First Catalogue

> **Status:** Snapshot 2026-12-25, recorded by owner directive (ADR 0004). Vendor endpoints, limits and terms change; re-check them before adapter work, before each release and before any public-display plan. This is general information, not legal advice.

OChart's v1 data strategy is **keyless-first** for its live public feeds: no bundled API keys, no accounts, no secrets. The app runs as a private local instance for the user; public hosted demos, redistribution and commercial display are outside v1 and need the relevant licences. Keyless is **not** licence-free: terms still restrict redistribution and public display.

Source notes: owner vault research dated 2026-12-25 - "Free Live Market Data Sources", "No-Account Trading Data Sources" and "Open Source TradingView Alternative Tech Stack". The notes' endpoint probes and docs checks are the evidence base; where a term or endpoint was unread, the table says so.

## 1. Policy and rules

1. **Keyless first.** Ship keyless public feeds that need no account or API key for a private local instance. Every user pulls data directly from the venue; OChart does not proxy or host data.
2. **No bundled keys or accounts.** BYOK adapters are later work; secrets never go in the repository, fixtures or logs. Placing orders always needs an account and API key and is outside v1.
3. **Classes, not marketing labels.** A source is **trading-grade** only with OHLCV history, real-time live updates (WebSocket), usable rate limits and enough depth. **Partial** sources (Polymarket price history + live WS with bars built from trades; Kalshi REST history/polling only) are labelled as such. **Reference** sources (daily FX) are never shown as live or intraday candles.
4. **Terms travel with the adapter.** Each adapter descriptor records capability flags, supported intervals/timeframes, history-depth notes, documented keyless rate limits, terms/attribution class and a snapshot date. UI credits/About show provider attribution and a plain-language local-use notice.
5. **No real venue data in the repo.** Deterministic tests use synthetic provider-shaped fixtures and local mock HTTP/WS servers. Real responses stay in opt-in live smoke tests outside the gate and are never committed; real market data is not bundled or redistributed by OChart.
6. **Fail isolated and explicitly.** One adapter blocked by region, rate limit or outage never breaks other panes. Feed states (live, reconnecting, stale, delayed, offline, replay) stay visible; never show stale data as live.
7. **Re-check before shipping.** Terms and limits are a 2026-12-25 snapshot. A release that adds or promotes an adapter re-reads the venue's current terms and records the date.

## 2. Delivery waves

| Wave | Issue | Sources | Class |
|---|---|---|---|
| Wave 1 (M4 release gate) | #9 | Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit | Trading-grade keyless crypto (REST history + WS live) |
| Wave 2 (fast-follow, before `v0.1.0-beta.1` unless promoted) | #10 | Bitget, Gate.io, KuCoin, MEXC, Bitstamp, Bitfinex, dYdX | Trading-grade keyless crypto (thinner verification; terms not read in the snapshot) |
| Prediction markets (fast-follow) | #11 | Polymarket (partial-plus), Kalshi (REST candlesticks only) | Polymarket: price history + public CLOB WS, build candles from trades; Kalshi: keyless REST, **WS needs an API key** |
| Daily FX reference (fast-follow) | #12 | Frankfurter, ECB Data Portal, open.er-api.com | Reference only (daily, no live stream) |
| Not keyless - import / later BYOK | - | US equities/ETFs, live FX, traditional futures | CSV/JSON import now; user-key adapters later |

M4 grows from 4 to 5 weeks for wave 1; the named trade-off is in [ADR 0004](adr/0004-keyless-data-sources.md). Wave 2 is tracked for the beta window and is not part of the wave-1 exit gate unless the owner promotes it.

## 3. Trading-grade crypto venues

All venues below serve public REST + WebSocket market data with **no API key** (REST endpoints probed unauthenticated on 2026-12-25; WebSocket support from vendor docs only - no live WebSocket handshake was performed in the research). Each covers only its own venue. Limits are the venues' published keyless limits unless marked secondary/unverified. Wave 2 venues and others whose terms were not read are unverified for public display.

| Venue | History REST | Depth / intervals | Live WebSocket | Published keyless limits | Terms class (2026-12-25) | Wave |
|---|---|---|---|---|---|---|
| **Binance** | `GET /api/v3/klines` (market-data-only host `data-api.binance.vision`) | 1s, 1m...1M; 1,000 bars/request, page by `startTime`/`endTime` to listing | `wss://stream.binance.com:9443/ws` (market-data-only `wss://data-stream.binance.vision`): `<symbol>@kline_<interval>`, `@trade`, `@aggTrade`, `@depth@100ms`, `@bookTicker` | 6,000 request weight/min/IP; WS 5 incoming msgs/s, 1,024 streams/connection, 300 connections/5 min/IP | API Market Data Terms v1.0 (4 Dec 2026): CC BY-NC-SA 4.0, attribution + share-alike, non-commercial; commercial use needs a licence; live public display unconfirmed (#567). Archive downloads use the separate Vision Dataset Terms v1.1 (21 Dec 2026) | 1 |
| **Bybit** | `GET /v5/market/kline` | Intervals 1, 3, 5, 15, 30, 60, 120, 240, 360, 720, D, W, M min; limit 1-1,000 (default 200) | `wss://stream.bybit.com/v5/public/spot` (also `/linear`, `/inverse`, `/option`): `kline.{interval}.{symbol}`, `publicTrade.{symbol}`, `orderbook.{depth}.{symbol}`, `tickers.{symbol}` | 600 req/5 s/IP; up to 1,000 market-data connections/IP | API Terms: own-use licence, no commercial exploitation of the APIs (6.9), no rights over content; no explicit redistribution clause found - unverified for public display | 1 |
| **OKX** | `GET /api/v5/market/candles` (latest 1,440 entries; max 300/request, default 100) and `/api/v5/market/history-candles` (older; max 300, default 100; 1s only last 3 months) | Bars 1s...1M | Candles: `wss://ws.okx.com/ws/v5/business` (`candle1m`...`candle1M`); books/trades/tickers: `wss://ws.okx.com/ws/v5/public` | Candles 40 req/2 s; history-candles 20 req/2 s | API Agreement §9.4: personal non-commercial use; no resale, redistribution, publication or display to third parties without written consent; applies equally to public endpoints | 1 |
| **Coinbase** | Advanced Trade `GET /api/v3/brokerage/market/products/{id}/candles` (ONE_MINUTE...ONE_DAY; max 350/request); Exchange `GET /api.exchange.coinbase.com/products/{id}/candles` (60/300/900/3600/21600/86400 s; docs max 300, probe returned 350) | 1m...1d native on Advanced Trade; Exchange granularities in seconds | `wss://advanced-trade-ws.coinbase.com`: `candles` (5-minute buckets updated every second), `ticker`, `ticker_batch`, `level2`, `market_trades`; Exchange `wss://ws-feed.exchange.coinbase.com`: `matches`, `ticker`, `level2`. Build 1m live bars from `matches`/`ticker` | WS connections and unauthenticated messages 8/s/IP (bursts up to 20); 100 client messages/s/IP | Market Data Terms (7 Aug 2026): personal/research only; no third-party display, redistribution or dissemination of data or derived works without written consent | 1 |
| **Kraken** | `GET /0/public/OHLC` | Up to 720 recent committed candles + current (721); intervals 1, 5, 15, 30, 60, 240, 1440, 10080, 21600 min -> 1m = 12 h, 1d about 2 y; deeper only via trades/archive | `wss://ws.kraken.com/v2`: `ohlc`, `trade`, `ticker`, `book` | REST call counter: Starter max 15, decay -0.33/s (Intermediate 20, -0.5/s; Pro 20, -1/s) | Global ToS (2 Dec 2026): content only for your own benefit; no third-party apps interacting with content without written consent; no scraping | 1 |
| **Hyperliquid** | `POST /info` with `candleSnapshot` | 1m...1M; **most recent 5,000 candles only** (1m about 3.5 days; 1h about 208 days) | `wss://api.hyperliquid.xyz/ws`: `candle`, `trades`, `l2Book`, `allMids`, `bbo` | REST 1,200 weight/min/IP; WS 10 connections, 30 new/min, 1,000 subscriptions, 2,000 messages/min | Terms of Use: no market-data redistribution clause found - unverified for public display | 1 |
| **Deribit** | `GET /api/v2/public/get_tradingview_chart_data` | Resolutions 1, 3, 5, 10, 15, 30, 60, 120, 180, 360, 720, 1D, D | `wss://www.deribit.com/ws/api/v2`: `chart.trades.{instrument}.{resolution}`, public trades/book channels | Credit-based per sub-account, tier-dependent (published limits not read) | Options/perps venue; full redistribution clause not read - unverified for public display | 1 |
| **Bitget** | `GET /api/v2/spot/market/candles` | Spot candles (probe 200) | `wss://ws.bitget.com/v2/ws/public`: `candle1m`, `books5`, `trade` (kline on UTA v3) | 20/s/IP market data; 8,000/IP/min | Terms not read | 2 |
| **Gate.io** | `GET /api/v4/spot/candlesticks` | 1s...30d | `spot.candlesticks`, `spot.trades`, `spot.order_book` (WS URL not directly read) | 200 req/10 s per endpoint per IP | Terms not read | 2 |
| **KuCoin** | `GET /api/v1/market/candles?type=1min` | Spot candles (probe 200) | `POST /api/v1/bullet-public` -> token + endpoint; topic `/market/candles:{symbol}_{type}` | About 2,000 req/30 s per IP (secondary) | Terms not read | 2 |
| **MEXC** | `GET /api/v3/klines` | Min1...Month1; default 500 | `wss://wbs-api.mexc.com/ws`: `spot@public.kline.v3.api.pb@<SYMBOL>@<interval>` (protobuf decode needed) | Weight 1 per IP per call | Terms not read | 2 |
| **Bitstamp** | `GET /api/v2/ohlc/{pair}/` | Step 60-259200 s; limit 1-1,000 | `wss://ws.bitstamp.net` (channel names not verified) | 400 req/s; 10,000 req/10 min default | Terms not read | 2 |
| **Bitfinex** | `GET /v2/candles/trade:{tf}:{symbol}/hist` | Limit param (100 default) | `wss://api-pub.bitfinex.com/ws/2`: channel `candles`, key `trade:1m:tBTCUSD` | 30 req/min | Terms not read | 2 |
| **dYdX** | `GET https://indexer.dydx.trade/v4/candles/perpetualMarkets/{ticker}?resolution=1MIN` (probe 200; `api.dydx.trade` does not resolve, `/v4/candles/{ticker}` returns 404) | Perpetual market candles | Indexer WebSocket candles channel (docs naming inconsistent - verify) | Not read | Terms not read | 2 |
| **Binance.US** | Same API shape as Binance (probe 200) | Same shape; lower liquidity | `wss://stream.binance.us:9443` | Presumed as Binance | Terms not read; region variant, not a separate wave-1 adapter | Held |

**Aggregators are not trading sources.** CoinGecko's Keyless Public API (no key, about 5 calls/min shared IP pool, attribution; OHLC only 30m over 1-2 days, 4h over 3-30 days, 4d beyond, 365-day cap, no WebSocket) and CoinPaprika Free (latest full day and today only; historical OHLCV returns 402) cannot drive a live chart. CoinCap (`rest.coincap.io/v3` returns 401 / x402 prepaid keys) and CryptoCompare (401 key required, free tier retired per secondary sources) need keys. Skip them as chart feeds.

### Tick timeframes and trade-feed coverage (issue #72)

Tick bars (`1T`, `10T`, `100T`, `1000T` and custom `<N>T`) are built from individual venue trades, not candles. Each wave-1 descriptor declares its honest trade-feed support (`VenueDescriptor::trade_history`) and a note; DEMO, DATASET and the placeholder adapter declare none, so tick timeframes stay disabled for them. The trade-history REST shapes below were implemented from the venues' public API documentation; they were **not** live-verified in this environment in issue #72 (the opt-in live smoke test `live_trade_smoke_all_venues` exists and is ignored by default).

| Venue | Live trade WebSocket | Trade-history REST | Tick coverage |
|---|---|---|---|
| **Binance** | `<symbol>@trade` on data-stream.binance.vision (event `e=trade`: `t,p,q,T,m`; `m=true` means maker buyer, aggressor sold) | `GET /api/v3/aggTrades?symbol=<symbol>&limit=<n>&endTime=<ms>` | **TimeRange** 1,000 trades/request; older tick bars page backwards with `endTime` |
| **Bybit** | `publicTrade.<SYMBOL>` on `/v5/public/spot` (`T,S,v,p,i`) | `GET /v5/market/recent-trade?category=spot&symbol=<symbol>&limit=<n>` | **Recent** 1,000 trades/request, newest only, no end cursor: older tick bars are unavailable |
| **OKX** | channel `trades` with `arg.instId` on `/ws/v5/public` (`tradeId,px,sz,side,ts`) | `GET /api/v5/market/trades?instType=SPOT&instId=<instId>&limit=<n>` | **Recent** 500 trades/request, newest only: older tick bars are unavailable |
| **Coinbase** | `market_trades` on advanced-trade-ws (`product_id,trade_id,price,size,time,side`) | `GET /api/v3/brokerage/market/products/{id}/trades?limit=<n>` | **Recent** 1,000 trades/request, newest only: older tick bars are unavailable |
| **Kraken** | v2 `trade` channel on ws.kraken.com/v2 (`symbol,side,price,qty,trade_id,timestamp`) | `GET /0/public/Trades?pair=<pair>&count=<n>` | **Recent** 1,000 trades/request, newest only: older tick bars are unavailable |
| **Hyperliquid** | `trades` channel (subscription `{type:"trades",coin}`; `coin,side,px,sz,time,tid`) | none (public `/info` has no trade-history endpoint) | **StreamOnly**: tick bars start from the first observed live trade; trades missed while disconnected cannot be backfilled |
| **Deribit** | `trades.<instrument>.100ms` channel (`trade_id,timestamp,price,amount,direction`) | `GET /api/v2/public/get_last_trades_by_instrument?instrument_name=<name>&count=<n>&end_timestamp=<ms>` | **TimeRange** 1,000 trades/request; older tick bars page backwards with `end_timestamp` |

Candle intervals and tick trade feeds are separate capabilities: `VenueDescriptor::interval` still maps the eight time timeframes only, and tick series are validated against the trade feed. Binance backfill uses aggregate trades (`a` ids namespaced `a:<id>`, `p,q,T,m`) while its live stream uses individual `@trade` events (`t` ids namespaced `t:<id>`). The tick builder deduplicates every trade by both venue id and canonical `(time, price, quantity, side)` fingerprint, so single-fill aggregate rows overlapping live fills across the unrelated id namespaces are removed; two identical fills are treated as one. A multi-fill aggregate trade still cannot match individual fills by fingerprint, so bar grouping at the snapshot/reconnect boundary may differ slightly from the live stream. Trades from the other venues carry stable ids across REST and WebSocket. See [docs/adapters.md](adapters.md) for the trait methods, fixtures and limitations.

## 4. Prediction markets (keyless partial)

| Source | History | Live | Keyless limits | Terms / caveats |
|---|---|---|---|---|
| **Polymarket** (partial-plus) | Data API v2 `GET https://data-api.polymarket.com/v2/prices-history?token_id=<token_id>`: 1m >= 7 days, 5m >= 60 days, 30m >= 90 days; 3h/12h buckets permanent to 2022-11-18; explicit start/end <= 15 days. Gamma metadata `GET https://gamma-api.polymarket.com/markets`. Old CLOB `GET /prices-history` and `POST /batch-prices-history` return **410 Gone** (removed 11 Dec 2026) | Public CLOB market WS `wss://ws-subscriptions-clob.polymarket.com/ws/market`: `book`, `price_change`, `last_trade_price`, `tick_size_change`; send PING every 10 s | Prices-history 200 req/10 s; Data API v2 general 800 req/10 s; CLOB general 9,000 req/10 s (`/book` 1,500); top-level general 15,000 req/10 s; Gamma general 4,000 req/10 s | **No native OHLC** - build candles from trades/price events and label them as derived. Terms of Use (11 Aug 2026): no resale/redistribution to Capital Market Clients or market data distributors without written agreement; personal dashboard OK, redistribution grey |
| **Kalshi** (partial, REST only) | `GET https://api.elections.kalshi.com/trade-api/v2/markets`; candlesticks `GET /trade-api/v2/series/{series_ticker}/markets/{ticker}/candlesticks?start_ts=&end_ts=&period_interval=1` (1, 60 or 1440 minutes; max 5,000 periods/request); historical `/trade-api/v2/historical/markets/{ticker}/candlesticks` | **WebSocket requires an API key at the handshake** (`KALSHI-ACCESS-KEY`, `-SIGNATURE`, `-TIMESTAMP`); public-data channels still ride the authenticated connection. No keyless live stream: REST history/polling only | Unauthenticated limits are separate and unpublished (100 req/s applies to authenticated API keys) | Developer Agreement v1.1: API use is "expressly limited to facilitating a members own trading on the Exchange"; no sharing with third parties without written authorisation; data licence via Kalshi Builders |

## 5. Daily FX reference (keyless, not trading-grade)

| Source | History | Live | Key | Terms |
|---|---|---|---|---|
| **Frankfurter** | Daily ECB reference rates; 219 currencies + 39 other assets; history to 1948 | None | No | MIT; open source; official central-bank data |
| **ECB Data Portal** | Daily euro reference rates | None | No | Official publication |
| **open.er-api.com** | Daily rates | None | No | Attribution required |

No keyless intraday FX feed was found. OANDA v20 needs an account (demo or live; internal-use licence) and is later BYOK; TrueFX live streaming is paid; Dukascopy free historical export is personal/non-commercial and not a live feed.

## 6. Not keyless: equities, ETFs and other asset classes

- **US equities/ETFs:** no official keyless real-time feed found. Real-time and near-real-time need an account/key: Alpaca Basic (IEX-only real-time, 15-min-delayed SIP, 30 WS symbols, history older than latest 15 min; OAuth BYOK), Tiingo Starter (24x5 consolidated-derived realtime + IEX per vendor docs, 50 req/h, 1,000 req/day, 500 unique symbols/month, 1 GB/month, internal/personal only; BYOK Developer Program), Finnhub free (60 calls/min, personal only), Twelve Data Basic (8 credits/min, 800/day, personal/internal only), Massive Stocks Basic (EOD, 2 years, 5 calls/min), Alpha Vantage (25 req/day), EODHD/FMP/Marketstack (free EOD tiers; EODHD's sandbox adds 15-min delayed data). None are in v1 keyless; never bundle keys; public display needs business/redistribution terms.
- **Unofficial/undocumented keyless equities:** Yahoo chart (unofficial/undocumented; 1m limited to 8 days per request, 422 for a 1-month 1m request; no WS; the yfinance wrapper describes itself as research/educational only), api.nasdaq.com (undocumented; `/chart` timed out), Stooq (JS challenge; free data ends **1 January 2027**). Do not ship as bundled adapters; use CSV/JSON import.
- **Live traditional futures/commodities:** no keyless feed found. OANDA demo is account-based FX/CFDs, internal use. Exchange futures data is licensed (e.g. Barchart OnDemand from $500/month).
- **TradingView data:** display-only, not licensable for a charting product. **ccxt** (MIT) and **cryptofeed** (AGPL-3.0) are connectors, not data licences; OChart builds its own clients and does not bundle them.
- **Execution:** placing orders always needs an account and API key; out of scope for v1.

## 7. Attribution and terms handling

- **Binance:** API Market Data Terms v1.0 (4 Dec 2026) license API datasets under CC BY-NC-SA 4.0: non-commercial, attribution and share-alike; commercial licensing excluded; "non-commercial open-source data science evaluations" are listed as permitted. Live public display is not confirmed (public-data issue #567, 21 Dec 2026). Keep attribution and share-alike for derived datasets; keep API terms and archive Vision terms separate.
- **OKX / Coinbase / Kraken:** public endpoints do not grant redistribution or third-party display. Personal local use only.
- **Polymarket / Kalshi:** personal local dashboard/bot use fits; redistribution and public display are restricted.
- **Frankfurter / ECB / open.er-api:** daily reference only; MIT/official/attribution.
- OChart v1 runs as a private local instance with no hosted demo and no server. Any future public hosted display, shared dataset or commercial feature needs a fresh terms review and the relevant licences before it ships.
- Provider names are used for identification only; OChart is not affiliated with or endorsed by any venue. Keep "TradingView" out of product names/logos (descriptive comparisons only).

## 8. Adapter implementation notes (M4)

- Map each venue's symbols and intervals to canonical `SeriesKey`; support OChart timeframes 1m, 5m, 15m, 30m, 1h, 4h, 1d, 1w natively where the venue offers them, otherwise aggregate from 1m in `ochart-data`.
- Respect venue-specific limits and depth caps; surface short-history limits (Kraken 720 candles, Hyperliquid 5,000 candles, Binance/Bybit page-by-page) as explicit capabilities rather than silent truncation.
- Binance defaults to the market-data-only hosts (`data-api.binance.vision`, `wss://data-stream.binance.vision`); Coinbase 1m live bars aggregate trades/ticker because its `candles` channel is 5-minute buckets; MEXC needs bounded protobuf decoding; KuCoin needs the bullet-public token step; dYdX uses `indexer.dydx.trade`.
- Test fixtures are **synthetic provider-shaped payloads** (not recorded venue responses and not real market data). Opt-in live smoke tests run outside the gate and never write venue data into the repository.
- Instrument discovery (issue #55, metadata and v2 cache in issue #69): each adapter fetches its venue's tradable instrument list on background workers (`fetch_symbols`), now with a description and market type per symbol (`Spot`, `Perp`, `Future`), and the app caches it per venue in the local workspace (`symbols-<venue>.cache`, format v2 with metadata, legacy v1 readable, 24 h TTL, stale-while-revalidate, corrupt files quarantined with a warning). Startup prewarms every live venue catalog in the background (at most three workers at a time) and the centred symbol search popup combines all seven sources with source/market filters and OChart-original vector source badges. No instrument list or price is bundled or committed; only the token-free public endpoints listed in [docs/adapters.md](adapters.md) section 3 are queried directly from the user's PC. Venue-specific scope and exclusions (quotes, instrument kinds, legacy codes) are documented there; the counts on 2026-12-26 were 54 listed before vs 5,481 after (Binance 1,200, Bybit 467, OKX 1,260, Coinbase 899, Kraken 1,240, Hyperliquid 177, Deribit 238).
- Tick timeframes (issue #72): trade-feed support per venue is declared in `VenueDescriptor::trade_history` (section 3 above); older tick history is paged only where the venue accepts an end-time cursor, recent-only venues stop pagination honestly, and Hyperliquid is marked stream-only rather than faking history.
- Venue server clocks: the same public endpoints expose a time query per venue (Hyperliquid has no working time query and uses the HTTP `Date` header, whole-second resolution); the helper is opt-in per call and used only for the local chart countdown.
- Terms and limits were read on 2026-12-25 and change. Re-read before implementation and before a release.
