# Running-app latency instrumentation

Issue #183. Adds honest, bounded latency measurement to the Electron app without telemetry, secrets, or changes to normal production network behavior.

## Measurement definitions

| Metric | Start | End | Status |
| --- | --- | --- | --- |
| `messageToScreen` | `WebSocket` `message` event in Electron main (`src/main/ipc.ts`), timestamp captured before decoding/size checks and forwarded as the optional 3rd argument of `net:socket:message` | End of `commitLive` in `src/ui/shell.ts` (`controller.setBars` + watchlist/status DOM refresh inside the `requestAnimationFrame` callback) | **Measured** in production and test-mode runs |
| `exchangeToScreen` | Venue/exchange event emission time | Same frame commit | **Unavailable** (`available: false`) |

`exchangeToScreen` is deliberately reported as unavailable: `Bar.time` is the **UTC bucket-open time**, not the exchange event timestamp, and the renderer receives validated `Bar` objects from `src/data/**` rather than raw provider payloads. Claiming exchange-to-screen from `Bar.time` would be misleading. A real event timestamp must be parsed from a venue payload and propagated to the renderer before this metric can be enabled.

### Clock alignment and stale-timestamp guard

Both processes use `performance.timeOrigin + performance.now()` (epoch-aligned monotonic milliseconds). Main captures `receivedAt` at the WebSocket message event; the shell reads `latestReceivedAt` from `window.ochart.onSocketMessage` when a live bar is applied, keeps the freshest receipt timestamp for the coalesced frame, and computes `(performance.timeOrigin + performance.now()) - pendingReceivedAt` in `commitLive`. `latestReceivedAt` tracks the freshest message across all active sockets (the app runs a single live feed at a time via `LiveFeed`), so a commit is attributed to the newest message received before it rather than to a per-bar parsed timestamp. Both `latestReceivedAt` and `pendingReceivedAt` are cleared in `loadPaneData` (before history load and before `startLive`), `destroyPanes` and on every `commitLive`, so REST history/backfill commits never emit bogus `messageToScreen` samples (verified by a symbol-switch E2E test). Negative or >60 s deltas are discarded rather than reported. Percentiles are nearest-rank over a bounded rolling window of the last **2,000** samples (`droppedSamples` counts evictions).

`messageToScreen` is *receipt to committed rAF frame*, i.e. a close upper bound for on-screen presentation. It does not include main/renderer `timeOrigin` skew or hardware compositor/vsync presentation time (`--disable-gpu` is used in E2E).

### Public read-only API

- `window.ochart.latencyStats()` — returns a fresh plain-object snapshot of `messageToScreen` (`count/p50/p95/p99/max`), `exchangeToScreen` (`available: false`, `reason`), `lastBarCount`, `droppedSamples`, `windowSize`, and `clock`.
- `window.ochartLatency` — write-only `recordMessageToScreen(latencyMs, barCount)` and `reset()`, called by `src/ui/shell.ts`. The bounded sample store and percentile math live in `src/main/preload.ts` (unit-tested in `tests/e2e/latency-store.spec.ts`). No payloads, URLs, headers, credentials, or network calls are stored or sent anywhere.

## Baseline (in-process only, from `bench/latency/report.md`)

Rebased onto fresh `origin/main` @ `cf35632` (PR #179 added `bench/latency/report.md`; PRs #188/#189 added #181/#182). The citation below resolves on `main`.

Hardware: AMD Ryzen 5 2600, Windows 10 Pro 10.0.19045 x64, Node v26.4.0; 25 warmup + 1,000 measured iterations. `t0` was *after* main-process WebSocket receive and IPC; end was `ChartRenderer.render` on a `MockDrawContext` (no real Canvas2D compositor).

- Pure in-process CPU path (`coalesceMs=0`): `0.012–0.123 ms` p50 across all 7 venues and timeframes (e.g. binance 1m bars `0.036 / 0.054 / 0.120 / 0.674 ms` p50/p95/p99/max).
- App default `coalesceMs=16`, 1m: `30.72–30.83 ms` p50 and `31.51–31.90 ms` p95 across the 7 venues (binance: `30.810 / 31.895 / 31.999 / 32.201 ms`). On this host `setTimeout(fn, 16)` takes ~30.8 ms; adding a `requestAnimationFrame` wait (~16.7 ms at 60 Hz) gives an expected fixed floor of ~47–48 ms plus ~0.1 ms CPU work.
- The report's "exchange -> screen" figures (`573–1643 ms` estimates) were explicitly estimates from live WS first-candle probes plus the in-process pipeline, **not** true end-to-end measurements.

## Running-app test (`tests/e2e/latency.spec.ts`)

A narrowly scoped **env-var gated** (`OCHART_LATENCY_TEST=1`) mock bridge is registered in `src/main/ipc.ts` and `src/main/preload.ts` only when that variable is set. It is off by default; a separate E2E assertion explicitly unsets the variable and verifies `window.ochartLatencyTest` is `undefined` in a normal launch. In test mode, `fetchJson` parses `interval=1s|1m|5m` from the REST URL and returns deterministic synthetic Binance-shaped klines, `openSocket` parses `@kline_1s|1m|5m` from the WS URL and returns `mock-latency`, and `emitMockMessage(text)` rejects payloads whose `k.t` is not aligned to that interval's bucket before sending the exact production `net:socket:message` IPC channel with `receivedAt` captured in main. All URL/socket allowlist checks and production code paths stay unchanged. **No live internet is used in the E2E suite, and no real venue data is committed.**

The test launches Electron with `--disable-gpu`, switches the UI timeframe through `1s`, `1m` and `5m`, waits for 500 synthetic history bars and the interval-specific subscription, resets the recorder, and injects **10,000** synthetic Binance kline WebSocket messages per timeframe in 250 bursts × 40 messages. `LiveFeed` coalescing, venue parsing, `applyLiveBar`, `controller.setBars` and the rAF commit all execute on the real production path. Final bar count is 10,500 per timeframe. Each timeframe asserts `>= 200` samples, `>= 10,000` bars, `p95 < 100 ms`, `exchangeToScreen.available === false`, and zero page errors, and prints `p50/p95/p99/max`. Two additional tests verify: (a) `latencyStats()` returns a read-only independent snapshot with the mock bridge disabled by default, and (b) a history commit after a symbol switch records **0** new latency samples; `tests/e2e/latency-store.spec.ts` unit-tests nearest-rank percentiles, 2,000-sample eviction and `reset()` on the real preload store.

### Commands and real results

Run from the git root (`E:\AI Vault\OChart\.worktrees\183-latency` for this branch; equivalently `app/` on `main` after merge):

| Command | Result |
| --- | --- |
| `npm run lint` | Passed (0 errors, 0 warnings) |
| `npm run typecheck` | Passed |
| `npm test` | 35 test files passed, 228 tests passed |
| `npm run test:e2e` | 9 passed (1.1 m), including 4 latency specs |

Recorded latency output from the full `npm run test:e2e` run on the rebased tree (p50 / p95 / p99 / max in ms):

```
[latency 1s] samples=250 bars=10500 p50=13.55ms p95=26.93ms p99=28.26ms max=29.67ms dropped=0 exchangeToScreen=unavailable
[latency 1m] samples=250 bars=10500 p50=13.07ms p95=27.71ms p99=28.98ms max=29.33ms dropped=0 exchangeToScreen=unavailable
[latency 5m] samples=252 bars=10501 p50=14.31ms p95=27.72ms p99=29.22ms max=41.77ms dropped=0 exchangeToScreen=unavailable
```

The measured floor (~13–28 ms p50/p95) is consistent with the ~30.8 ms `coalesceMs=16` timer plus the rAF commit under batched traffic, confirming that instrumentation sees the real IPC + coalesce + frame-commit path rather than only in-process CPU work.

## Opt-in read-only live probe (`bench/latency/live-probe.mjs`)

Probes the seven already-allowlisted venue WebSocket endpoints from `VENUE_SPECS` (default 1m symbol, subscription messages from the venue spec) using Node's global `WebSocket` — no Electron app, no API keys, no writes, short timeout (default 4,500 ms per venue, override with `OCHART_PROBE_TIMEOUT_MS`).

```
npm run build && node bench/latency/live-probe.mjs
```

**Real output recorded on 2027-01-02** (Windows host, `timeout 4500ms` per venue):

```
Venue | Open ms | First message ms | URL | Error
binance | 636.82 | 917.62 | wss://data-stream.binance.vision/ws/btcusdt@kline_1m | -
bybit | 522.57 | 617.45 | wss://stream.bybit.com/v5/public/spot | -
okx | 760.4 | 909.22 | wss://ws.okx.com/ws/v5/business | -
coinbase | 1445.55 | 1721.26 | wss://advanced-trade-ws.coinbase.com | -
kraken | 1166.56 | 1166.85 | wss://ws.kraken.com/v2 | -
hyperliquid | 302.56 | 408.31 | wss://api.hyperliquid.xyz/ws | -
deribit | 1299.18 | 1563.28 | wss://www.deribit.com/ws/api/v2 | -

Result: 7/7 venues received a first message.
```

Limitations: the **first message may be an ack/heartbeat, not a candle**; this script measures client WS open and first-message arrival only, excluding Electron main IPC, `LiveFeed` coalescing, rAF, compositor and any exchange event timestamp. It is **not** a message-received-to-screen or exchange-to-screen measurement and is not part of the deterministic gate.

## Honest limitations / unverified

- **Exchange-to-screen is NOT measured** (reported as unavailable). Real exchange event timestamps are not parsed or propagated; the live probe above does not establish exchange event time.
- **Hardware paint / compositor presentation is NOT measured.** The end timestamp is the rAF frame commit after `controller.setBars` and DOM updates; `--disable-gpu` avoids GPU variance, and Chromium `DrawFrame`/`PresentFrame` tracing was not used.
- **Synthetic payloads only in E2E:** 10,000 identical-shape Binance kline events per timeframe (1s/1m/5m), one venue, one pane. Real mixed-venue traffic, >=100k-bar stress and live-app venue matrix remain unverified.
- **AC5 (#181/#182 shell wiring completed in PR #198):** `src/ui/shell.ts` passes cached bars as `startLive` preload and uses `updateFormingBar`/`createFrameCoalescer` for forming commits with full `setBars` fallback. The final main numbers below reflect this wired path.
- Clock skew between main and renderer `performance.timeOrigin` is assumed sub-millisecond on the same host; a future cross-process calibration would tighten sub-ms accuracy.

## Final packaged-app live verification (2027-01-02, `main` @ `9342b963`)

- `npm run check`: lint clean, typecheck clean, Vitest **51 files / 381 tests passed**, licence audit 359/0, advisories 0, secret scan 228 files / 0 hits, build OK.
- `npm run test:e2e`: **19 passed** (mock E2E latency p95 `1s=70.06 ms`, `1m=65.77 ms`, `5m=65.41 ms` at ~10,600-11,000 bars; packaged `.exe` run: `68.83 / 66.92 / 62.33 ms`); `fullArrayCopies=1` vs 60 pre-#198.
- `npm run package:win` + `./scripts/smoke-win.ps1`: installer built, `OCHART_PACKAGED_SMOKE_OK pid=16468`; 19/19 E2E passed against `release/win-unpacked/O-Chart.exe`.
- `node bench/latency/live-probe.mjs`: **7/7 venues** received a first WebSocket message (first-message 443.52-1820.24 ms).
- **Real live end-to-end:** packaged `O-Chart.exe` configured via workspace to Binance `BTCUSDT` 1m reached `FEED · LIVE` with 501 bars; `window.ochart.latencyStats()` recorded **11 real WebSocket message-to-screen samples, p50 17.84 ms, p95 19.05 ms, p99 19.05 ms, max 19.05 ms** (`exchangeToScreen` still unavailable: venue event timestamps are not exposed to the renderer). Visible quarantine warning banner also confirmed from a corrupt local workspace file.
