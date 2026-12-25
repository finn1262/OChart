# Synthetic provider-shaped venue fixtures

Everything under this folder is **synthetic** test data shaped like each venue's public API
payloads. It is not recorded venue output and contains no real market data or prices (ADR 0004,
docs/data-sources.md section 8). Values follow one simple arithmetic pattern: for bar index i
(0..=9) opening at 2026-01-01T00:00:00Z plus i minutes, open = 100 + i, high = open + 2.5,
low = open - 1.5, close = open + 0.75 and volume = 10 + i. Prices are round synthetic numbers
near 100 with fixed decimal text; they do not correspond to any real market.

| Venue | history.json | ws_kline.json | ws_trade.json |
| --- | --- | --- | --- |
| Binance | GET /api/v3/klines array of 10 closed 1m kline arrays | kline event for bar 9 with x=false (forming) | unrelated trade event that handle_ws_message ignores |
| Bybit | GET /v5/market/kline response, newest first | kline.1.BTCUSDT snapshot with confirm=false (forming) | unrelated publicTrade snapshot ignored |
| OKX | GET /api/v5/market/history-candles response, newest first; bar 9 has confirm=0 | candle1m frame for bar 9 with confirm=0 | unrelated trades frame ignored |
| Coinbase | GET Advanced Trade candles response, newest first (10 closed candles) | market_trades update with three trades in the 00:09 bucket (listed newest first to exercise sorting) | second market_trades update adding one trade at 00:09:30Z |
| Kraken | GET /0/public/OHLC response (XXBTZUSD), 10 rows with the last row being the current candle | ohlc update frame for the 00:09 candle | unrelated trade frame ignored |
| Hyperliquid | POST /info candleSnapshot array of 10 candles | candle frame for the 00:09 minute | unrelated trades frame ignored |
| Deribit | GET get_tradingview_chart_data parallel arrays for 10 one-minute ticks | chart.trades.BTC-PERPETUAL.1 update for the 00:09 minute | unrelated ticker frame ignored |

Notes:

- Timestamps are UTC epoch milliseconds (or seconds/RFC 3339 where the venue uses those).
- Coinbase trade times are RFC 3339 UTC text; the adapter parses them and builds bars from
  observed trades, so its ws_kline fixture is a trade message rather than a candle.
- Stateful fixtures (Kraken, Hyperliquid, Deribit) represent the first message of a stream and
  therefore produce a forming update; rollover to closed bars is covered by unit and mock-server
  tests that construct the following adjacent-bucket messages.
- The committed files are consumed directly by crate unit tests (include_str!) and by the local
  mock HTTP/WS integration tests. Real venue responses appear only in opt-in live smoke tests
  (OCHART_LIVE_SMOKE=1) and are never written to the repository.

See docs/adapters.md for the adapter API, venue matrix and live smoke results.
