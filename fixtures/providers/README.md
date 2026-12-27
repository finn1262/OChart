# Synthetic provider-shaped venue fixtures

Everything under this folder is **synthetic** test data shaped like each venue's public API
payloads. It is not recorded venue output and contains no real market data or prices (ADR 0004,
docs/data-sources.md section 8). Values follow one simple arithmetic pattern: for bar index i
(0..=9) opening at 2026-01-01T00:00:00Z plus i minutes, open = 100 + i, high = open + 2.5,
low = open - 1.5, close = open + 0.75 and volume = 10 + i. Prices are round synthetic numbers
near 100 with fixed decimal text; they do not correspond to any real market.

| Venue | history.json | ws_kline.json | ws_trade.json |
| --- | --- | --- | --- |
| Binance | GET /api/v3/klines array of 10 closed 1m kline arrays | kline event for bar 9 with x=false (forming) | `@trade` event for BTCUSDT (trade 1, price 109.5, qty 0.1, m=true -> sell); handle_ws_message ignores it, parse_ws_trades reads it |
| Bybit | GET /v5/market/kline response, newest first | kline.1.BTCUSDT snapshot with confirm=false (forming) | `publicTrade.BTCUSDT` snapshot with trade-1 (price 109.5, qty 0.1, Buy); candle parser ignores it, trade parser reads it |
| OKX | GET /api/v5/market/history-candles response, newest first; bar 9 has confirm=0 | candle1m frame for bar 9 with confirm=0 | `trades` channel frame for BTC-USDT (tradeId 1, px 109.5, sz 0.1, buy, ts 1767226170000); candle parser ignores it, trade parser reads it |
| Coinbase | GET Advanced Trade candles response, newest first (10 closed candles) | market_trades update with three trades in the 00:09 bucket (listed newest first to exercise sorting) | second market_trades update adding trade 103 at 00:09:30Z (used by the 1m trade-built bar tests and the tick trade parser) |
| Kraken | GET /0/public/OHLC response (XXBTZUSD), 10 rows with the last row being the current candle | ohlc update frame for the 00:09 candle | v2 `trade` update for BTC/USD (trade_id 1, price 109.5, qty 0.1, buy, RFC3339 timestamp); ohlc parser ignores it, trade parser reads it |
| Hyperliquid | POST /info candleSnapshot array of 10 candles | candle frame for the 00:09 minute | `trades` channel frame for coin BTC (tid 1, side B, px 109.5, sz 0.1); candle parser ignores it, trade parser reads it |
| Deribit | GET get_tradingview_chart_data parallel arrays for 10 one-minute ticks | chart.trades.BTC-PERPETUAL.1 update for the 00:09 minute | `trades.BTC-PERPETUAL.100ms` subscription notification (trade BTC-1, price 109.0, amount 1.0, buy, timestamp ms); candle parser ignores it, trade parser reads it |

Trade-history fixtures (synthetic, provider-shaped; issue #72; four trades ids 1..=4 at 2026-01-01T00:09:01Z..:04Z, prices 109.0/110.0/108.5/109.75, sizes 1.0/0.5/2.0/0.25, sides Buy/Sell/Buy/Sell, newest first where the venue returns newest first):

| Venue | File | Response shape | Adapter support |
| --- | --- | --- | --- |
| Binance | trade_history.json | GET /api/v3/aggTrades array of `{a,p,q,f,l,T,m,M}` ascending | TimeRange (1,000/request, endTime paging) |
| Bybit | trade_history.json | GET /v5/market/recent-trade `{retCode,retMsg,result:{category,list:[{execId,symbol,price,size,side,time}],nextPageCursor},time}` newest first | Recent (1,000/request, newest only) |
| OKX | trade_history.json | GET /api/v5/market/trades `{code,msg,data:[{instId,tradeId,px,sz,side,ts}]}` newest first | Recent (500/request, newest only) |
| Coinbase | trade_history.json | GET /api/v3/brokerage/market/products/{id}/ticker?limit=<n> `{trades:[{trade_id,product_id,price,size,time,side}]}` newest first | Recent (public ticker snapshot, capped at 100/request; OChart recent-only) |
| Kraken | trade_history.json | GET /0/public/Trades `{error:[],result:{XXBTZUSD:[[price,vol,timeSec,side,ordertype,misc,trade_id],...],last}}` newest first | Recent (1,000/request, newest only) |
| Hyperliquid | (none) | No public REST trade-history endpoint exists | StreamOnly (live trades only; missed trades cannot be backfilled) |
| Deribit | trade_history.json | GET /api/v2/public/get_last_trades_by_instrument `{jsonrpc,id,result:{trades:[{trade_id,instrument_name,timestamp,price,amount,direction}],has_more}}` newest first | TimeRange (1,000/request, end_timestamp paging) |

Instrument-list fixtures (synthetic, provider-shaped; issue #55):

| Venue | File(s) | Response shape | Symbols that survive the adapter scope |
| --- | --- | --- | --- |
| Binance | symbols.json | GET /api/v3/exchangeInfo `{timezone, serverTime, symbols[]}` with symbol, status, baseAsset, quoteAsset, isSpotTradingAllowed | 8 listed (BTCUSDT, ETHUSDT, XAAAUSDT, XBBBUSDT, XCCCUSDC, XDDDBTC, XEEEETH, XFFFTRY); excludes non-tradable, non-spot, JPY quote, non-ASCII base, suffix-ambiguous USDTUSD/BNBUSD and a duplicate |
| Bybit | symbols.json + symbols_page2.json | GET /v5/market/instruments-info two cursor pages (`nextPageCursor` in page 1, omitted on the last page) | 8 listed across both pages (BTCUSDT, ETHUSDT, XAAAUSDT, XBBBUSDT, XCCCEUR, XDDDUSDC, XHHHUSDT, XIIIBTC); excludes PreLaunch/Delisted, JPY quote and a duplicate |
| OKX | symbols.json | GET /api/v5/public/instruments?instType=SPOT `{code,msg,data[]}` with instId, baseCcy, quoteCcy, state | 7 listed (BTC-USDT, ETH-USDT, XAAA-USDT, XBBB-USDC, XCCC-EUR, XDDD-BTC, XEEE-TRY); excludes suspend/preopen and a duplicate |
| Coinbase | symbols.json + symbols_page2.json | GET /api/v3/brokerage/market/products two pages (`pagination.next_cursor` in page 1, empty on page 2) | 7 listed (BTC-USD, ETH-USD, XAAA-USDC, XDDD-EUR, XEEE-GBP, XFFF-BTC, XGGG-INR); excludes delisted and trading-disabled products and a duplicate |
| Kraken | symbols.json | GET /0/public/AssetPairs `{error:[],result:{KEY:{altname,wsname,base,quote,status}}}` | 8 listed (ETHUSD, XAAAUSD, XBBBUSD, XBTUSD, XCCCEUR, XDDDUSDT, XEEEETH, XHHHGBP); excludes cancel_only/post_only, short altname, CHF quote, PYUSD mis-split, legacy XBT quote and a duplicate |
| Hyperliquid | symbols.json | POST /info {"type":"meta"} `{universe:[{name,szDecimals,maxLeverage,marginTableId,isDelisted?}]}` | 5 listed (BTC, ETH, XAAA, XBBB, kPEPE); excludes delisted entries, a name with ':' and a duplicate |
| Deribit | symbols.json | GET /api/v2/public/get_instruments `{jsonrpc,result:[{instrument_name,kind,state,is_active,...}]}` | 6 listed (BTC-27MAR26, BTC-PERPETUAL, ETH-PERPETUAL, SOL_USDC-PERPETUAL, XAAA_USDC-PERPETUAL, XBBB-25DEC26); excludes options, closed/inactive instruments, a name with a space and a duplicate |

Server-clock responses are plain JSON literals embedded in crates/ochart-adapters/tests/symbols.rs
(synthetic timestamps; Hyperliquid uses a synthetic HTTP Date header with HTTP 422).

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
