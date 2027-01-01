# OChart Electron + TS in-process latency baseline

- Generated (UTC): 2027-01-01T18:20:20.508Z (finished 2027-01-01T18:20:25.962Z)
- Hardware: AMD Ryzen 5 2600 Six-Core Processor, 12 logical cores, 11.93 GiB RAM
- OS: Microsoft Windows 10 Pro (10.0.19045, x64); Node v26.4.0
- Commands (from `E:\AI Vault\OChart\app`):
  - `npx esbuild tests/chart/mock-canvas.ts --bundle --format=esm --platform=neutral --outfile=bench/latency/mock-canvas.mjs`
  - `node bench/latency/baseline.mjs`

## What is measured

t0 = the instant the raw fixture WebSocket JSON string is delivered to the renderer `onSocketMessage` listener (i.e. after main-process WebSocket receive and IPC). End = completion of `ChartRenderer.render` (static history layer + overlay) on the exact `MockDrawContext` from `tests/chart/mock-canvas.ts`.

Path: `BridgeVenueAdapter` (JSON.parse + `spec.parsers.candleMessage`/`tradeMessage` + `LiveBarAggregator` where native interval != target) -> `LiveFeed.queueBar` / coalesce timer / `SeriesStore.upsertForming` -> `applyLiveBar` -> controller-equivalent `setBars` (`viewport.bars` copy, `EnvelopeCache.clear`, `refitPrice`) -> `ChartRenderer.render`.

Excluded: Electron main-process WebSocket receive, `net:socket:message` IPC, `requestAnimationFrame` scheduling, real DOM Canvas2D rasterization/compositor, status-bar/watchlist DOM updates, indicator computation. Fixtures are the synthetic `fixtures/providers/<venue>/*` payloads (SIMBTC), with 500 fixture-derived history bars and close/volume/price varied per iteration so the forming bar always changes.

All tables show **p50 / p95 / p99 / max in ms** over 25 warmup + 1000 measured iterations per cell.

Windows timer granularity on this host: `setTimeout(fn, 0..8)` takes ~15.98 ms and `setTimeout(fn, 16)` ~30.8 ms. The pure-work matrix substitutes only 0 ms coalesce timers with `setImmediate` inside the harness to expose the CPU data path; the app-default `coalesceMs=16` table uses real native timers. `renderFrameMs` is draw-call submission to `MockDrawContext` (~58 ops/frame), not real Canvas2D rasterization or compositor presentation.

## Matrix: pure in-process pipeline, coalesceMs=0 (app simulation without coalescing wait)

| Venue | TF | Path | Native | Total p50/p95/p99/max | Parse p50/p95/p99/max | Coalesce+commit p50/p95/p99/max | Render frame p50/p95/p99/max |
| --- | --- | --- | --- | --- | --- | --- | --- |
| binance | 1s | bars | 1s | 0.048 / 0.085 / 0.342 / 0.643 | 0.008 / 0.015 / 0.024 / 0.066 | 0.018 / 0.034 / 0.311 / 0.597 | 0.021 / 0.037 / 0.049 / 0.268 |
| binance | 1m | bars | 1m | 0.036 / 0.054 / 0.120 / 0.674 | 0.006 / 0.008 / 0.011 / 0.049 | 0.011 / 0.017 / 0.056 / 0.639 | 0.019 / 0.027 / 0.038 / 0.105 |
| binance | 5m | bars | 5m | 0.036 / 0.063 / 0.091 / 1.468 | 0.005 / 0.008 / 0.013 / 0.036 | 0.011 / 0.018 / 0.041 / 1.411 | 0.020 / 0.032 / 0.055 / 0.180 |
| binance | 1h | bars | 1h | 0.034 / 0.055 / 0.090 / 1.084 | 0.005 / 0.008 / 0.012 / 0.053 | 0.010 / 0.016 / 0.026 / 1.043 | 0.019 / 0.026 / 0.036 / 0.135 |
| binance | 1D | bars | 1d | 0.034 / 0.039 / 0.054 / 1.029 | 0.005 / 0.006 / 0.009 / 0.038 | 0.009 / 0.012 / 0.019 / 1.000 | 0.019 / 0.021 / 0.030 / 0.148 |
| binance | 1W | bars | 1d | 0.042 / 0.065 / 0.097 / 1.038 | 0.007 / 0.012 / 0.021 / 0.049 | 0.012 / 0.028 / 0.049 / 0.997 | 0.021 / 0.036 / 0.049 / 0.174 |
| binance | 1M | bars | 1d | 0.022 / 0.044 / 0.077 / 0.651 | 0.007 / 0.010 / 0.025 / 0.117 | 0.008 / 0.014 / 0.022 / 0.623 | 0.007 / 0.017 / 0.037 / 0.116 |
| binance | 1T | trades | - | 0.113 / 0.154 / 0.225 / 1.339 | 0.004 / 0.007 / 0.013 / 0.194 | 0.091 / 0.127 / 0.183 / 1.289 | 0.017 / 0.022 / 0.042 / 0.202 |
| bybit | 1s | trades | - | 0.037 / 0.054 / 0.103 / 1.405 | 0.005 / 0.007 / 0.012 / 0.067 | 0.012 / 0.018 / 0.033 / 1.377 | 0.020 / 0.027 / 0.045 / 0.165 |
| bybit | 1m | bars | 1 | 0.035 / 0.056 / 0.084 / 1.572 | 0.007 / 0.011 / 0.018 / 0.088 | 0.011 / 0.017 / 0.026 / 1.540 | 0.018 / 0.025 / 0.035 / 0.114 |
| bybit | 5m | bars | 5 | 0.033 / 0.055 / 0.152 / 1.363 | 0.005 / 0.008 / 0.012 / 0.033 | 0.010 / 0.019 / 0.074 / 1.331 | 0.018 / 0.026 / 0.042 / 0.214 |
| bybit | 1h | bars | 60 | 0.032 / 0.042 / 0.053 / 1.722 | 0.005 / 0.006 / 0.009 / 0.017 | 0.010 / 0.012 / 0.015 / 1.681 | 0.018 / 0.025 / 0.031 / 0.231 |
| bybit | 1D | bars | D | 0.032 / 0.034 / 0.041 / 0.898 | 0.004 / 0.005 / 0.006 / 0.016 | 0.009 / 0.010 / 0.013 / 0.862 | 0.018 / 0.020 / 0.024 / 0.120 |
| bybit | 1W | bars | D | 0.033 / 0.038 / 0.052 / 0.768 | 0.006 / 0.007 / 0.011 / 0.033 | 0.009 / 0.010 / 0.015 / 0.741 | 0.018 / 0.020 / 0.027 / 0.117 |
| bybit | 1M | bars | D | 0.017 / 0.024 / 0.032 / 1.286 | 0.006 / 0.008 / 0.011 / 0.022 | 0.006 / 0.009 / 0.011 / 1.256 | 0.006 / 0.008 / 0.010 / 0.028 |
| bybit | 1T | trades | - | 0.110 / 0.172 / 0.228 / 2.137 | 0.006 / 0.010 / 0.019 / 0.075 | 0.082 / 0.131 / 0.182 / 2.082 | 0.019 / 0.038 / 0.060 / 0.134 |
| okx | 1s | bars | 1s | 0.030 / 0.038 / 0.065 / 0.912 | 0.005 / 0.007 / 0.011 / 0.063 | 0.008 / 0.012 / 0.019 / 0.875 | 0.016 / 0.019 / 0.030 / 0.190 |
| okx | 1m | bars | 1m | 0.031 / 0.041 / 0.071 / 2.456 | 0.005 / 0.007 / 0.014 / 0.044 | 0.009 / 0.013 / 0.022 / 2.396 | 0.018 / 0.022 / 0.037 / 0.195 |
| okx | 5m | bars | 5m | 0.029 / 0.051 / 0.073 / 1.303 | 0.005 / 0.009 / 0.015 / 0.082 | 0.008 / 0.015 / 0.023 / 1.275 | 0.016 / 0.028 / 0.039 / 0.232 |
| okx | 1h | bars | 1H | 0.030 / 0.046 / 0.071 / 2.140 | 0.005 / 0.007 / 0.011 / 0.031 | 0.008 / 0.012 / 0.018 / 2.088 | 0.018 / 0.025 / 0.042 / 0.236 |
| okx | 1D | bars | 1D | 0.029 / 0.033 / 0.046 / 1.244 | 0.004 / 0.005 / 0.009 / 0.131 | 0.008 / 0.009 / 0.014 / 1.217 | 0.017 / 0.019 / 0.026 / 0.114 |
| okx | 1W | bars | 1D | 0.031 / 0.046 / 0.067 / 1.489 | 0.005 / 0.009 / 0.014 / 0.037 | 0.008 / 0.012 / 0.018 / 1.459 | 0.017 / 0.025 / 0.032 / 0.156 |
| okx | 1M | bars | 1D | 0.019 / 0.033 / 0.051 / 2.771 | 0.006 / 0.011 / 0.016 / 0.048 | 0.006 / 0.011 / 0.017 / 2.696 | 0.006 / 0.011 / 0.019 / 0.094 |
| okx | 1T | trades | - | 0.096 / 0.141 / 0.155 / 1.274 | 0.006 / 0.009 / 0.015 / 0.040 | 0.072 / 0.114 / 0.122 / 1.235 | 0.018 / 0.022 / 0.031 / 0.124 |
| coinbase | 1s | trades | - | 0.032 / 0.047 / 0.073 / 2.427 | 0.007 / 0.010 / 0.014 / 0.049 | 0.009 / 0.013 / 0.018 / 2.390 | 0.017 / 0.025 / 0.030 / 0.175 |
| coinbase | 1m | bars | ONE_MINUTE | 0.035 / 0.053 / 0.079 / 2.323 | 0.007 / 0.013 / 0.019 / 0.073 | 0.011 / 0.017 / 0.029 / 2.254 | 0.017 / 0.026 / 0.029 / 0.124 |
| coinbase | 5m | bars | FIVE_MINUTE | 0.032 / 0.055 / 0.073 / 2.979 | 0.006 / 0.011 / 0.014 / 0.028 | 0.009 / 0.015 / 0.019 / 2.927 | 0.017 / 0.029 / 0.041 / 0.111 |
| coinbase | 1h | bars | ONE_HOUR | 0.031 / 0.042 / 0.063 / 2.041 | 0.006 / 0.009 / 0.014 / 0.038 | 0.009 / 0.012 / 0.018 / 1.996 | 0.017 / 0.021 / 0.030 / 0.239 |
| coinbase | 1D | bars | ONE_DAY | 0.032 / 0.037 / 0.053 / 2.900 | 0.006 / 0.008 / 0.011 / 0.061 | 0.009 / 0.011 / 0.015 / 2.838 | 0.017 / 0.020 / 0.028 / 0.117 |
| coinbase | 1W | bars | ONE_DAY | 0.033 / 0.039 / 0.061 / 1.937 | 0.007 / 0.009 / 0.016 / 0.022 | 0.009 / 0.011 / 0.016 / 1.903 | 0.017 / 0.019 / 0.030 / 0.096 |
| coinbase | 1M | bars | ONE_DAY | 0.020 / 0.027 / 0.043 / 1.277 | 0.007 / 0.010 / 0.017 / 0.081 | 0.006 / 0.009 / 0.013 / 1.259 | 0.006 / 0.008 / 0.013 / 0.040 |
| coinbase | 1T | trades | - | 0.123 / 0.199 / 0.267 / 3.919 | 0.007 / 0.013 / 0.019 / 0.124 | 0.096 / 0.153 / 0.213 / 3.806 | 0.019 / 0.032 / 0.063 / 0.254 |
| kraken | 1s | trades | - | 0.033 / 0.045 / 0.075 / 3.260 | 0.006 / 0.012 / 0.021 / 0.054 | 0.009 / 0.013 / 0.019 / 3.209 | 0.017 / 0.021 / 0.037 / 0.194 |
| kraken | 1m | bars | 1 | 0.034 / 0.046 / 0.067 / 2.120 | 0.007 / 0.009 / 0.015 / 0.050 | 0.009 / 0.013 / 0.021 / 2.078 | 0.017 / 0.021 / 0.031 / 0.101 |
| kraken | 5m | bars | 5 | 0.031 / 0.036 / 0.052 / 3.090 | 0.006 / 0.007 / 0.009 / 0.049 | 0.009 / 0.011 / 0.014 / 3.005 | 0.017 / 0.019 / 0.030 / 0.280 |
| kraken | 1h | bars | 60 | 0.031 / 0.044 / 0.080 / 1.161 | 0.006 / 0.009 / 0.016 / 0.035 | 0.009 / 0.012 / 0.024 / 1.124 | 0.017 / 0.021 / 0.037 / 0.109 |
| kraken | 1D | bars | 1440 | 0.031 / 0.051 / 0.063 / 1.998 | 0.006 / 0.010 / 0.013 / 0.309 | 0.008 / 0.014 / 0.018 / 1.955 | 0.017 / 0.028 / 0.033 / 0.104 |
| kraken | 1W | bars | 1440 | 0.032 / 0.043 / 0.063 / 2.201 | 0.007 / 0.010 / 0.015 / 0.073 | 0.008 / 0.012 / 0.016 / 2.132 | 0.017 / 0.021 / 0.034 / 0.160 |
| kraken | 1M | bars | 1440 | 0.019 / 0.032 / 0.040 / 1.660 | 0.007 / 0.012 / 0.016 / 0.034 | 0.006 / 0.009 / 0.012 / 1.641 | 0.006 / 0.010 / 0.015 / 0.029 |
| kraken | 1T | trades | - | 0.109 / 0.142 / 0.200 / 1.606 | 0.006 / 0.008 / 0.014 / 0.102 | 0.083 / 0.114 / 0.158 / 1.567 | 0.018 / 0.021 / 0.038 / 0.113 |
| hyperliquid | 1s | trades | - | 0.017 / 0.026 / 0.049 / 1.491 | 0.005 / 0.007 / 0.013 / 0.044 | 0.008 / 0.012 / 0.025 / 1.466 | 0.004 / 0.005 / 0.010 / 0.041 |
| hyperliquid | 1m | bars | 1m | 0.014 / 0.024 / 0.036 / 0.097 | 0.004 / 0.007 / 0.011 / 0.061 | 0.006 / 0.011 / 0.017 / 0.069 | 0.003 / 0.005 / 0.008 / 0.084 |
| hyperliquid | 5m | bars | 5m | 0.012 / 0.014 / 0.021 / 0.065 | 0.004 / 0.004 / 0.007 / 0.052 | 0.006 / 0.007 / 0.010 / 0.024 | 0.003 / 0.003 / 0.005 / 0.021 |
| hyperliquid | 1h | bars | 1h | 0.012 / 0.020 / 0.026 / 2.418 | 0.004 / 0.006 / 0.007 / 0.014 | 0.006 / 0.009 / 0.014 / 2.404 | 0.003 / 0.005 / 0.006 / 0.031 |
| hyperliquid | 1D | bars | 1d | 0.012 / 0.014 / 0.022 / 0.069 | 0.004 / 0.004 / 0.006 / 0.039 | 0.005 / 0.006 / 0.010 / 0.015 | 0.003 / 0.003 / 0.005 / 0.058 |
| hyperliquid | 1W | bars | 1d | 0.013 / 0.016 / 0.023 / 0.043 | 0.004 / 0.005 / 0.008 / 0.020 | 0.006 / 0.007 / 0.011 / 0.029 | 0.003 / 0.004 / 0.004 / 0.026 |
| hyperliquid | 1M | bars | 1d | 0.013 / 0.026 / 0.057 / 1.432 | 0.005 / 0.008 / 0.012 / 0.151 | 0.005 / 0.014 / 0.027 / 1.417 | 0.003 / 0.005 / 0.007 / 0.118 |
| hyperliquid | 1T | trades | - | 0.070 / 0.112 / 0.175 / 1.097 | 0.005 / 0.007 / 0.011 / 0.070 | 0.050 / 0.082 / 0.133 / 1.063 | 0.015 / 0.027 / 0.046 / 0.231 |
| deribit | 1s | trades | - | 0.031 / 0.036 / 0.050 / 1.841 | 0.005 / 0.007 / 0.010 / 0.029 | 0.009 / 0.011 / 0.016 / 1.811 | 0.016 / 0.018 / 0.025 / 0.177 |
| deribit | 1m | bars | 1 | 0.029 / 0.049 / 0.068 / 1.454 | 0.005 / 0.009 / 0.013 / 0.076 | 0.008 / 0.013 / 0.019 / 1.409 | 0.016 / 0.028 / 0.032 / 0.118 |
| deribit | 5m | bars | 5 | 0.028 / 0.035 / 0.052 / 1.555 | 0.004 / 0.005 / 0.009 / 0.013 | 0.008 / 0.010 / 0.016 / 1.526 | 0.016 / 0.019 / 0.027 / 0.166 |
| deribit | 1h | bars | 60 | 0.034 / 0.040 / 0.045 / 2.109 | 0.005 / 0.006 / 0.009 / 0.018 | 0.009 / 0.011 / 0.015 / 2.052 | 0.020 / 0.023 / 0.028 / 0.213 |
| deribit | 1D | bars | 1D | 0.028 / 0.033 / 0.045 / 1.135 | 0.004 / 0.005 / 0.007 / 0.018 | 0.008 / 0.009 / 0.013 / 1.099 | 0.016 / 0.018 / 0.026 / 0.140 |
| deribit | 1W | bars | 1D | 0.031 / 0.051 / 0.060 / 2.608 | 0.005 / 0.010 / 0.015 / 0.057 | 0.008 / 0.014 / 0.019 / 2.558 | 0.017 / 0.029 / 0.036 / 0.123 |
| deribit | 1M | bars | 1D | 0.017 / 0.020 / 0.027 / 0.037 | 0.005 / 0.006 / 0.008 / 0.014 | 0.005 / 0.007 / 0.008 / 0.012 | 0.006 / 0.007 / 0.012 / 0.024 |
| deribit | 1T | trades | - | 0.096 / 0.125 / 0.143 / 2.347 | 0.005 / 0.006 / 0.010 / 0.034 | 0.073 / 0.101 / 0.109 / 2.305 | 0.018 / 0.020 / 0.029 / 0.103 |

## App default coalescing (`coalesceMs=16`), 1m, 1000 iterations per venue

| Venue | Total p50/p95/p99/max | Coalesce+commit p50/p95/p99/max | Render frame p50/p95/p99/max |
| --- | --- | --- | --- |
| binance | 30.810 / 31.895 / 31.999 / 32.201 | 30.717 / 31.801 / 31.914 / 32.027 | 0.043 / 0.133 / 0.210 / 0.255 |
| bybit | 30.816 / 31.869 / 32.002 / 32.132 | 30.749 / 31.799 / 31.937 / 32.032 | 0.041 / 0.075 / 0.115 / 0.266 |
| okx | 30.827 / 31.841 / 31.980 / 32.064 | 30.755 / 31.771 / 31.894 / 31.980 | 0.043 / 0.073 / 0.106 / 0.248 |
| coinbase | 30.775 / 31.509 / 31.938 / 32.053 | 30.702 / 31.438 / 31.873 / 31.990 | 0.041 / 0.071 / 0.097 / 0.163 |
| kraken | 30.809 / 31.805 / 31.970 / 32.227 | 30.732 / 31.730 / 31.886 / 32.150 | 0.040 / 0.068 / 0.090 / 0.173 |
| hyperliquid | 30.758 / 31.583 / 31.947 / 32.064 | 30.720 / 31.552 / 31.914 / 32.027 | 0.015 / 0.026 / 0.037 / 0.080 |
| deribit | 30.720 / 31.864 / 31.958 / 32.090 | 30.658 / 31.802 / 31.886 / 32.009 | 0.042 / 0.073 / 0.096 / 0.227 |

Each message is delivered alone and awaited, so the 16 ms coalescing timer is fully paid per message; under continuous live traffic the app batches multiple updates into one `flushPending` commit and defers the render to `requestAnimationFrame` (up to ~16.7 ms extra).

## Live public keyless probes (read-only, <= 4.5s each)

URLs come exclusively from `VENUE_SPECS` in `src/data/adapters/*.ts` with the default 1m symbol; no API keys. REST measures request start -> full response body; WS measures `new WebSocket()` -> first message whose `candleMessage` parser returns >= 1 bar.

| Venue | REST url | REST ms / bars | WS url | WS open ms | WS first candle ms | Error |
| --- | --- | --- | --- | --- | --- | --- |
| binance | https://data-api.binance.vision/api/v3/klines?symbol=BTCUSDT&interval=1m&limit=10 | 333.3884 (10 bars, HTTP 200) | wss://data-stream.binance.vision/ws/btcusdt@kline_1m | 476.7644 | 1472.0726 | - |
| bybit | https://api.bybit.com/v5/market/kline?category=spot&symbol=BTCUSDT&interval=1&limit=10 | 199.2581 (10 bars, HTTP 200) | wss://stream.bybit.com/v5/public/spot | 440.478 | 542.6328 | - |
| okx | https://www.okx.com/api/v5/market/candles?instId=BTC-USDT&bar=1m&limit=10 | 304.9531 (10 bars, HTTP 200) | wss://ws.okx.com/ws/v5/business | 631.8587 | 761.4719 | - |
| coinbase | https://api.coinbase.com/api/v3/brokerage/market/products/BTC-USD/candles?granularity=ONE_MINUTE&limit=10 | 574.5904 (10 bars, HTTP 200) | wss://advanced-trade-ws.coinbase.com | 1332.1654 | 1612.2164 | - |
| kraken | https://api.kraken.com/0/public/OHLC?pair=XBTUSD&interval=1 | 270.296 (721 bars, HTTP 200) | wss://ws.kraken.com/v2 | - | - | WS: timeout 4500ms waiting for first candle message |
| hyperliquid | https://api.hyperliquid.xyz/info | ERR HTTP 422: Failed to deserialize the JSON body into the target type | wss://api.hyperliquid.xyz/ws | 204.3315 | 939.2656 | - |
| deribit | https://www.deribit.com/api/v2/public/get_tradingview_chart_data?instrument_name=BTC-PERPETUAL&resolution=1 | ERR HTTP 400: {"usOut":1798827624607219,"usIn":1798827624607214,"usDiff":5,"testnet":false,"jsonrpc":"2.0","error":{"message":"Invalid params","data":{"reason":"value require | wss://www.deribit.com/ws/api/v2 | - | - | REST: HTTP 400: {"usOut":1798827624607219,"usIn":1798827624607214,"usDiff":5,"testnet":false,"jsonrpc":"2.0","error":{"message":"Invalid params","data":{"reason":"value require; WS: timeout 4500ms waiting for first candle message |

## Exchange -> screen estimate (NOT a full app measurement)

Estimate = live WS first-candle latency + in-process pipeline p50 (coalesceMs=0) or p50 (coalesceMs=16), for 1m on each venue where the live probe succeeded. It excludes main-process IPC, rAF and compositor time, and assumes one candle message arrives at a time.

| Venue | WS first candle ms | + pipeline p50 (coalesce=0) | Estimate ms | + pipeline p50 (coalesce=16) | Estimate ms |
| --- | --- | --- | --- | --- | --- |
| binance | 1472.0726 | 0.036 | 1472.109 | 30.810 | 1502.882 |
| bybit | 542.6328 | 0.035 | 542.668 | 30.816 | 573.449 |
| okx | 761.4719 | 0.031 | 761.503 | 30.827 | 792.298 |
| coinbase | 1612.2164 | 0.035 | 1612.252 | 30.775 | 1642.991 |
| kraken | n/a | - | n/a | - | n/a |
| hyperliquid | 939.2656 | 0.014 | 939.279 | 30.758 | 970.024 |
| deribit | n/a | - | n/a | - | n/a |

## What a true end-to-end app measurement requires

1. Launch the packaged Electron app (`npm run package:win` / `release\win-unpacked\O-Chart.exe`) with a Playwright hook (`playwright.config.ts` + `@playwright/test` are already installed), configure each venue + 1m symbol in the UI, and instrument timestamps at: main-process `WebSocket` `message` event (`src/main/ipc.ts`), `net:socket:message` arrival in the preload/renderer, `LiveFeed` `onBar`, `commitLive`/`ChartControllerImpl.setBars`, and `requestAnimationFrame` completion / compositor frame presentation (e.g. Chromium tracing `devtools.timeline` `DrawFrame`/`PresentFrame`).
2. Capture each venue over >= 1000 real messages and report both "message received -> screen" and "exchange -> screen", where the latter needs a monotonic clock shared between main and renderer (or `performance.timeOrigin`-aligned timestamps) and includes exchange-to-main network time.
3. Add an opt-in debug-only timestamp hook (behind a build/env flag) or use Chromium DevTools Protocol tracing without modifying production behavior; baseline here deliberately avoids production instrumentation.

Note: `1R` is not a timeframe accepted by `src/data/timeframes.ts` (`T`, `s`, `m`, `h`, `D`, `W`, `M`); `1W`/`1M` cover the range-like higher timeframes. Because `LiveFeed.start` requires REST history, for `1T` (all venues) and `1s` (bybit, coinbase, kraken, hyperliquid, deribit) the harness wraps the adapter with a 1m REST history shim while streaming the real venue trade-aggregation path.
