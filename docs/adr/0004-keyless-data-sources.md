# ADR 0004 - Keyless-first public data sources

- **Status:** Accepted (owner-directed 2026-12-25)
- **Deciders:** OChart owner
- **Related:** [ADR 0001](0001-architecture.md), [data source catalogue](../data-sources.md), issues #8-#12

## Context

Plan v2.0 / D1 named three public crypto venues (Binance, Coinbase, Kraken) as the first wedge and left real data sources pending owner-supplied details. On 2026-12-25 the owner supplied three research notes ("Free Live Market Data Sources", "No-Account Trading Data Sources", "Open Source TradingView Alternative Tech Stack") and directed OChart to prefer **more free public feeds that need no API key**.

The research snapshot found:

- Crypto is the only trading-grade keyless asset class: 15 venues offer public REST history + WebSocket live updates without a key or account.
- Prediction markets are keyless for Polymarket price history and public CLOB WebSocket (no native OHLC; candles must be built from trades/price events). Kalshi REST candlesticks are keyless, but its WebSocket requires an API key at the handshake and is therefore not keyless live.
- FX keyless sources are daily references only (Frankfurter/ECB/open.er-api); no keyless live FX, traditional-futures or official real-time US-equity feed was found.
- Keyless is not licence-free: OKX, Coinbase and Kraken bar third-party display/redistribution; Binance's API terms are CC BY-NC-SA 4.0 with live public display unconfirmed; Polymarket and Kalshi restrict redistribution. OChart v1 is a private local instance (no server/hosted demo), which fits personal local use.

## Decision

1. **Adopt a keyless-first public data strategy for v1.** No bundled API keys, accounts or secrets. Each user's local OChart instance connects directly to keyless public endpoints; no OChart proxy or hosted public data service exists in v1. Keyless does not mean licence-free: personal local use only, provider attribution/terms metadata per adapter, and no public redistribution or commercial display without the relevant licences.
2. **Wave 1 (M4 release gate, issue #9):** Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid and Deribit as first-class REST history + WebSocket live adapters.
3. **Wave 2 fast-follow (issue #10, targeted before `v0.1.0-beta.1` unless promoted):** Bitget, Gate.io, KuCoin, MEXC, Bitstamp, Bitfinex and dYdX. Terms for these venues were not read in the 2026-12-25 snapshot; re-check before shipping each adapter.
4. **Prediction markets (issue #11):** Polymarket as partial-plus (Data API v2 price history + Gamma metadata + public CLOB market WebSocket; build and label derived candles from trades/price events). Kalshi keyless REST candlesticks/polling only; its key-gated WebSocket is not keyless live and is excluded from v1 keyless feeds (optional BYOK later).
5. **FX reference (issue #12):** Frankfurter (primary, MIT, daily ECB reference rates), ECB Data Portal and open.er-api.com as daily reference-only sources, never presented as live/intraday candles.
6. **No keyless live equities/futures.** US equities/ETFs use CSV/JSON import in v1 and user-key adapters later (Alpaca Basic and Tiingo Starter are the documented BYOK paths); no bundled official keyless real-time equity feed was found. Yahoo chart is unofficial/undocumented (the yfinance wrapper describes itself as research/educational only) and is not a bundled adapter; api.nasdaq.com is undocumented; Stooq's free data ends 2027-01-01. Aggregators (CoinGecko keyless public, CoinPaprika free) are not trading-grade and are not feeds.
7. **Fixtures stay synthetic.** Because venue terms restrict redistribution of market data, deterministic tests use synthetic provider-shaped payloads and local mock servers. Real venue responses appear only in opt-in live smoke tests outside the gate and are never committed. This replaces the plan's earlier "recorded request/response fixtures" wording for venue adapters.
8. **Adapter descriptors carry the contract:** supported intervals/timeframes, history-depth limits, live support, documented rate limits, terms/attribution class and snapshot date. Feed states stay explicit; one failing or blocked venue never breaks other panes.

The detailed venue matrix, endpoints, limits and terms snapshot (2026-12-25) is in [docs/data-sources.md](../data-sources.md); re-check it before implementation and before each release. General information, not legal advice.

## Consequences

- **Scope and schedule:** D1/D5's three crypto venues expand to seven keyless crypto venues in wave 1 (issue #9), with seven more crypto venues (issue #10), prediction markets (#11) and daily FX references (#12) tracked as fast-follow issues; Binance.US stays held as a region variant, not a separate adapter. M4 grows from 4 to 5 weeks and the v1.0 estimate from 33-39 to 34-40 weeks; wave 2 is not in the M4 exit gate unless the owner promotes it. No server, accounts, order execution or bundled keys enter scope.
- **Maintenance:** each venue has its own API, rate limits and depth caps (for example Kraken's 720-candle cap, Hyperliquid's 5,000-candle cap, Coinbase's 5-minute candle buckets, MEXC protobuf WS, KuCoin bullet-public token). Adapter work is isolated per venue so one can be fixed or disabled without affecting others.
- **Compliance and trust:** no real venue data in the public repository; attribution and local-use notices; provider terms re-checked at each adapter change/release. Public hosted display or commercial use stays out of scope and needs owner approval plus licences.
- **No new dependencies or architecture changes:** `ochart-net` remains our own HTTP/1.1 + WebSocket client over the approved TLS foundation; adapters remain compile-in `ochart-adapters` implementations of the `DataAdapter` contract. M0 spikes and the placeholder adapter are unchanged.
