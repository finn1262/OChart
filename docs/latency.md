# Running-app latency instrumentation

Issue #183. Adds honest, bounded latency measurement to the Electron app without telemetry, secrets, or changes to normal production network behavior.

## Measurement definitions

| Metric | Start | End | Status |
| --- | --- | --- | --- |
| `messageToScreen` | `WebSocket` `message` event in Electron main (`src/main/ipc.ts`), timestamp captured before decoding/size checks and forwarded as the optional 3rd argument of `net:socket:message` | End of `commitLive` in `src/ui/shell.ts` (`controller.setBars` + watchlist/status DOM refresh inside the `requestAnimationFrame` callback) | **Measured** in production and test-mode runs |
| `exchangeToScreen` | Venue/exchange event emission time | Same frame commit | **Unavailable** (`available: false`) |

`exchangeToScreen` is deliberately reported as unavailable: `Bar.time` is the **UTC bucket-open time**, not the exchange event timestamp, and the renderer receives validated `Bar` objects from `src/data/**` rather than raw provider payloads. Claiming exchange-to-screen from `Bar.time` would be misleading. A real event timestamp must be parsed from a venue payload and propagated to the renderer before this metric can be enabled.

### Clock alignment

Both processes use `performance.timeOrigin + performance.now()` (epoch-aligned monotonic milliseconds). Main captures `receivedAt` at the WebSocket message event; the shell reads `latestReceivedAt` from `window.ochart.onSocketMessage` when a live bar is applied, keeps the freshest receipt timestamp for the coalesced frame, and computes `(performance.timeOrigin + performance.now()) - pendingReceivedAt` in `commitLive`. `latestReceivedAt` tracks the freshest message across all active sockets (the app runs a single live feed at a time via `LiveFeed`), so a commit is attributed to the newest message received before it rather than to a per-bar parsed timestamp. Both clocks are anchored to the same OS wall clock; typical main/renderer `timeOrigin` skew is sub-millisecond, and negative or >60 s deltas are discarded rather than reported. Percentiles are nearest-rank over a bounded rolling window of the last **2,000** samples (`droppedSamples` counts evictions).

`messageToScreen` is *receipt to committed rAF frame*, i.e. a close upper bound for on-screen presentation. It does not include main/renderer `timeOrigin` skew or hardware compositor/vsync presentation time (`--disable-gpu` is used in E2E).

### Public read-only API

- `window.ochart.latencyStats()` — returns a fresh plain-object snapshot of `messageToScreen` (`count/p50/p95/p99/max`), `exchangeToScreen` (`available: false`, `reason`), `lastBarCount`, `droppedSamples`, `windowSize`, and `clock`.
- `window.ochartLatency` — write-only `recordMessageToScreen(latencyMs, barCount)` and `reset()`, called by `src/ui/shell.ts`. The bounded sample store and percentile math live in `src/main/preload.ts`. No payloads, URLs, headers, credentials, or network calls are stored or sent anywhere.

## Baseline (in-process only, from `bench/latency/report.md`)

Hardware: AMD Ryzen 5 2600, Windows 10 Pro 10.0.19045 x64, Node v26.4.0; 25 warmup + 1,000 measured iterations. `t0` was *after* main-process WebSocket receive and IPC; end was `ChartRenderer.render` on a `MockDrawContext` (no real Canvas2D compositor).

- Pure in-process CPU path (`coalesceMs=0`): `0.012–0.123 ms` p50 across all 7 venues and timeframes (e.g. binance 1m bars `0.036 / 0.054 / 0.120 / 0.674 ms` p50/p95/p99/max).
- App default `coalesceMs=16`, 1m: `30.72–30.83 ms` p50 and `31.51–31.90 ms` p95 across the 7 venues (binance: `30.810 / 31.895 / 31.999 / 32.201 ms`). On this host `setTimeout(fn, 16)` takes ~30.8 ms; adding a `requestAnimationFrame` wait (~16.7 ms at 60 Hz) gives an expected fixed floor of ~47–48 ms plus ~0.1 ms CPU work.
- The report's "exchange -> screen" figures (`573–1643 ms` estimates) were explicitly estimates from live WS first-candle probes plus the in-process pipeline, **not** true end-to-end measurements.

## Running-app test (`tests/e2e/latency.spec.ts`)

A narrowly scoped **env-var gated** (`OCHART_LATENCY_TEST=1`) mock bridge is registered in `src/main/ipc.ts` and `src/main/preload.ts` only when that variable is set. It is off by default; a separate E2E assertion verifies `window.ochartLatencyTest` is `undefined` in a normal launch. In test mode, `fetchJson` returns deterministic synthetic 1m Binance-shaped klines, `openSocket` returns `mock-latency`, and `emitMockMessage(text)` sends the exact production `net:socket:message` IPC channel with `receivedAt` captured in main at the moment of injection. All URL/socket allowlist checks and production code paths stay unchanged. **No live internet is used, and no real venue data is committed.**

The test launches Electron with `--disable-gpu`, waits for the initial 500 synthetic history bars, and injects **10,000** synthetic Binance kline WebSocket messages in 250 bursts × 40 messages. `LiveFeed` coalescing, venue parsing, `applyLiveBar`, `controller.setBars` and the rAF commit all execute on the real production path. Final bar count is 10,500. It asserts `>= 200` samples, `>= 10,000` bars, `p95 < 100 ms`, `exchangeToScreen.available === false`, and zero page errors, then prints `p50/p95/p99/max`.

### Commands and real results

Run from the git root (`E:\AI Vault\OChart\.worktrees\183-latency` for this branch; equivalently `app/` on `main` after merge):

| Command | Result |
| --- | --- |
| `npm run lint` | Passed (0 errors, 0 warnings) |
| `npm run typecheck` | Passed |
| `npm test` | 33 test files passed, 183 tests passed |
| `npm run test:e2e` | 7 passed (24.9 s), including both latency tests |

Recorded latency output from the full `npm run test:e2e` run:

```
[latency] samples=250 bars=10500 p50=14.52ms p95=28.80ms p99=29.67ms max=30.38ms dropped=0 exchangeToScreen=unavailable
```

Earlier repeated targeted runs of `npx playwright test tests/e2e/latency.spec.ts` gave `p50=13.19–17.57 ms`, `p95=26.78–28.69 ms`, `p99=29.30–37.83 ms`, `max=29.80–48.94 ms` (250–259 samples, 10,500 bars, 0 dropped).

The measured floor (~16–30 ms) is consistent with the ~30.8 ms `coalesceMs=16` timer plus the rAF commit, confirming that instrumentation sees the real IPC + coalesce + frame-commit path rather than only in-process CPU work.

## Honest limitations / unverified

- **Exchange-to-screen is NOT measured** (reported as unavailable). Real venue network travel time, exchange event timestamps, and per-venue/per-timeframe live probes are outside this change; no opt-in live probe script was added here.
- **Hardware paint / compositor presentation is NOT measured.** The end timestamp is the rAF frame commit after `controller.setBars` and DOM updates; `--disable-gpu` avoids GPU variance, and Chromium `DrawFrame`/`PresentFrame` tracing was not used.
- **Synthetic payloads only:** 10,000 identical-shape Binance kline events, 1m timeframe, one venue, one pane. Real mixed-venue traffic, 1s/5m matrices, and 100k-bar stress are unverified.
- **#181/#182 APIs are not wired** into `src/ui/shell.ts` yet; their PRs were in flight when this branch was created. The current benchmark therefore includes the existing duplicate REST/backfill behavior and full `setBars` on forming ticks.
- Clock skew between main and renderer `performance.timeOrigin` is assumed sub-millisecond on the same host; a future cross-process calibration would tighten sub-ms accuracy.
