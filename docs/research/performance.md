# Performance — measured baseline and how to re-measure

Issue #237. **Date:** 2027-01-02. **Build:** dev build of worktree `237-research` (`docs/237-research` from `main` @ `ad44ef5c`, v0.3.1): `npm ci && npm run build`, then `electron .`.
**Hardware:** AMD Ryzen 5 2600 (6 cores / 12 threads), 11.93 GiB RAM, Windows 10 Pro 22H2 (10.0.19045, x64), Radeon RX 570 + Parsec Virtual Display Adapter + Virtual Display Driver, Node v26.4.0, npm 11.17.0, Electron 45.8.3, network via this host's public internet path.
**Isolation:** every running-app launch used a fresh `--user-data-dir` under the temp directory. The real `%APPDATA%\O-Chart` was never opened.

Every value below is a real output from a command on this host unless marked "(existing)" (taken from committed `bench/latency/report.md` / `docs/latency.md`, also dated 2027-01-02) or "unmeasured".

## 1. What each measurement does and does not include

| Measurement | Command | Start → end | Includes / excludes |
|---|---|---|---|
| Draw-call CPU submission (targets harness) | `node bench/latency/targets.mjs` | `performance.now()` around `ChartRenderer.render` for 400 pan/zoom frames | Includes:`ChartRenderer` draw-call submission to `MockRenderSurface` for 10,000 bars, 5 built-in study plot sets (SMA, EMA, Bollinger, RSI, ATR) and 50 drawings. **Excludes real Canvas2D rasterisation, DOM, GPU and compositor presentation.** |
| In-process symbol history (targets harness) | same command (second JSON block) | `performance.now()` around `DataEngine.loadHistory` with an in-memory bridge | 1,000 synthetic bars, uncached (first call) and cached (second call). Excludes Electron IPC, network and live sockets. |
| Live-update pipeline (existing) | `node bench/latency/baseline.mjs`; `tests/e2e/latency.spec.ts` | Raw fixture JSON delivered to renderer → `ChartRenderer.render` on `MockDrawContext`; E2E mock bridge: WS `message` in main → rAF commit | Existing committed results; see `bench/latency/report.md` and `docs/latency.md`. Excludes exchange event time, real Canvas2D, compositor. |
| Cold / warm app start | `node docs/research/probes/perf-probe.mjs` | `electron.launch` call → first window / bridge / canvas / status OHLC with a close price / `FEED · LIVE` / first live bar commit | Real app, real Binance public REST + WS, fresh profile (cold) and relaunch of the same profile with disk cache (warm); 3 profiles × (cold + warm). Includes Electron process start-up. |
| Symbol switch | `node docs/research/probes/probe3-final.mjs` | Option click dispatched (in-page rAF timeline) → pane title + status OHLC showing the new symbol's price band → feed chip LIVE again | Real Binance public REST + WS, warm app, 1m. Click dispatch itself (52–62 ms) is excluded from the history/live columns. |
| Direct REST history, 7 venues × 4 timeframes | `node docs/research/probes/rest-probe.mjs` | Node `fetch` inside `dist/data/adapters` `fetchHistory(limit 500)` → parsed bars | Public venue REST only. Excludes Electron, DataEngine cache, aggregation beyond the adapter's own. Single sample per cell, 300 ms gap. |
| CSV import + frame pacing | `node docs/research/probes/probe3-final.mjs [--gpu]` | Import button click → dialog reports "Imported N bars"; rAF deltas and CDP `Performance.getMetrics` during 3 s pan, 2.5 s wheel zoom, 2 s hover | Real running app, 1280x720 viewport, DEMO-BTC pane (offline deterministic tick source) with 10,000 or 100,000 imported synthetic 1m bars, 0 or 2 studies (SMA, RSI). `--disable-gpu` run is software-rendered Canvas2D; `--gpu` run launches Electron without `--disable-gpu` on the Radeon RX 570 host. **Both measure rAF (frame commit) cadence and main-thread task time, not compositor-presented frames.** |

rAF delta = time between successive `requestAnimationFrame` callbacks in the renderer (`16.7 ms` is one 60 Hz frame; a missed frame shows as `33.4 ms`). `mainThreadBusyPct` = CDP `TaskDuration` delta ÷ wall time of the sample window.

## 2. Baseline numbers

### 2.1 CPU draw-call submission and in-process history — `node bench/latency/targets.mjs`

Run on 2027-01-02 in this worktree (after `npm run build`):

| Scenario | p50 | p95 | p99 | max | Notes |
|---|---|---|---|---|---|
| 10,000 bars, 5 built-in study plot sets, 50 drawings, 400 pan+zoom frames | **1.19 ms** | **1.62 ms** | **8.67 ms** | **11.89 ms** | `opsPerFrame` 1,108,608; `meets60FpsCpu: true` (budget p95 ≤ 16.7 ms); CPU draw-call submission only. |
| Symbol history, 1,000 bars, in-process DataEngine | uncached **10.66 ms** | — | — | cached **8.53 ms** | Synthetic bridge; `cachedEqual: true`; excludes IPC/network. |

Earlier runs on the same host recorded in `docs/evidence.md` were 1.35 / 2.24 / 9.33 / 16.33 ms and 1.24 / 1.69 / 8.35 / 13.59 ms (uncached 29.50 ms, cached 15.78 ms), showing run-to-run variance on this CPU.

### 2.2 Existing pipeline and live-latency baselines (existing, on `main`)

From `bench/latency/report.md` (generated 2027-01-01) and `docs/latency.md` (final verification 2027-01-02 on `main` @ `9342b963`), not re-run here:

- Pure in-process pipeline (`coalesceMs=0`), 7 venues × timeframes: p50 0.012–0.123 ms; e.g. Binance 1m bars p50/p95/p99/max = 0.036 / 0.054 / 0.120 / 0.674 ms. `renderFrameMs` p50 0.003–0.043 ms (draw-call submission to `MockDrawContext`).
- App-default coalescing (`coalesceMs=16`), 1m: p50 30.720–30.827 ms, p95 31.509–31.895 ms across the 7 venues; floor is Windows timer granularity (`setTimeout(fn, 16)` ≈ 30.8 ms on this host).
- Existing live probe (`node bench/latency/live-probe.mjs`, 2027-01-02): 7/7 venues delivered a first WebSocket message (first-message 443.52–1820.24 ms); first message may be an ack/heartbeat, not a candle.
- Running-app packaged live verification (2027-01-02, real Binance BTCUSDT 1m): 11 real WS message-to-screen samples, p50 17.84 ms, p95 19.05 ms, p99 19.05 ms, max 19.05 ms. `exchangeToScreen` unavailable (bar time is bucket-open time).
- Mock-bridge E2E (`tests/e2e/latency.spec.ts`, 10,500+ bars): packaged p95 68.83 / 66.92 / 62.33 ms at 1s / 1m / 5m (receipt → rAF commit, 100 ms target).

### 2.3 Cold and warm start — BTCUSDT · 1m · Binance, default pane

From `electron.launch` call (ms). 3 fresh profiles (cold), then each profile relaunched (warm). All runs had `pageErrors: []` and `workspaceStatus.warnings: []`.

| Run | Window | `window.ochart` bridge | Canvas visible | History shown (status OHLC) | `FEED · LIVE` | First live bar commit | lastBarCount |
|---|---|---|---|---|---|---|---|
| **Cold 1** | 352 | 454 | 609 | 1021 | 1294 | 1815 | 500 |
| **Cold 2** | 327 | 424 | 605 | 1016 | 1269 | 2162 | 500 |
| **Cold 3** | 305 | 364 | 554 | 957 | 1209 | 4374 | 500 |
| Cold median | 327 | 424 | 605 | **1016** | **1269** | 2162 | 500 |
| **Warm 1** | 289 | 384 | 558 | 562 | 864 | 1848 | 500 |
| **Warm 2** | 287 | 374 | 547 | 550 | 825 | 1049 | 501 |
| **Warm 3** | 295 | 387 | 613 | 615 | 847 | 1333 | 500 |
| Warm median | 289 | 387 | 558 | **562** | **847** | 1333 | 500 |

- Cache written by the cold run: `workspace/cache/binance/btcusdt/1m.json` = 51,749 bytes and `workspace/cache/index.json` = 150 bytes.
- Cold 1/3 OHLC shows a one-price forming bar (`O = H = L = C`, asterisk = forming); Cold 2 shows a fully formed bar. The warm gain is ~400 ms (history 957–1021 ms → 550–615 ms); process start-up to canvas is ~550–610 ms in both cases.
- "First live bar commit" is when `window.ochart.latencyStats().lastBarCount` first becomes ≥ 400 (first WS kline committed); it varies 1.0–4.4 s with the 1m kline cadence at measurement time.

### 2.4 Symbol switch in the warm running app (1m, click → new price shown)

In-page rAF timeline; click dispatch took 52–62 ms and is excluded. "History shown" = first frame whose pane title is the new symbol and status OHLC close is in that symbol's price band (ETHUSDT 500–20,000; SOLUSDT 5–500; BTCUSDT > 10,000). "Live again" = first frame after that with `FEED · LIVE` (chip went LIVE → CONNECTING → LIVE in every switch). Single sample per switch.

| Switch | Cache state | `--disable-gpu` run: history shown / live again | `--gpu` run (no flag): history shown / live again |
|---|---|---|---|
| BTCUSDT → ETHUSDT | uncached | 87.1 ms / 363.2 ms | 89.9 ms / 382.3 ms |
| ETHUSDT → SOLUSDT | uncached | 356.6 ms / 664.4 ms | 416.7 ms / 699.3 ms |
| SOLUSDT → BTCUSDT | cached (from startup) | 16.5 ms / 268.6 ms | 2.7 ms / 271.9 ms |
| BTCUSDT → ETHUSDT (second time) | cached | 19.4 ms / 281.1 ms | 11.0 ms / 278.6 ms |

`firstLiveCommitMs` from the same probe is not reported: a stale tick from the previous symbol's socket can set `lastBarCount` during the switch, so it is not a reliable per-symbol live-commit timestamp (values ranged from 19 ms to 2.4 s). "Live again" is the robust signal.

### 2.5 Direct REST history per venue and timeframe (limit 500; one sample each)

`node docs/research/probes/rest-probe.mjs`, 2027-01-02T14:47Z. Values are ms; "bars" is the returned count.

| Venue | 1m | 5m | 1h | 1D | Bars returned |
|---|---|---|---|---|---|
| Binance | 422.3 | 80.4 | 81.0 | 80.9 | 500 each |
| Bybit | 242.0 | 78.6 | 82.5 | 85.1 | 500 each |
| OKX | 394.1 | 157.8 | 153.5 | 154.1 | **300 each** |
| Coinbase | 511.5 | 395.4 | 441.1 | 340.3 | **350 (1m/5m/1D), 349 (1h)** |
| Kraken | 532.2 | 291.7 | 294.1 | 292.2 | 500 each |
| Hyperliquid | HTTP 422 | HTTP 422 | HTTP 422 | HTTP 422 | — |
| Deribit | HTTP 400 | HTTP 400 | HTTP 400 | HTTP 400 | — |

- The first call per venue (1m column) includes connection setup and is consistently slower than later timeframes for the same venue.
- OKX (300) and Coinbase (350) cap a single response below 500; Hyperliquid HTTP 422 and Deribit HTTP 400 are live history failures. All of these are already in scope of #229 (price accuracy) and were commented there with these numbers for #235's before/after baseline.

### 2.6 CSV import and live frame pacing in the running app

Probe: `node docs/research/probes/probe3-final.mjs [--gpu]`, 1280x720, fresh isolated profile, DEMO-BTC pane (feed `DEMO`, no venue network), 1 pane. CSV files: `synthetic-1m-10k.csv` (569,312 bytes, 10,000 bars) and `synthetic-1m-100k.csv` (5,530,218 bytes, 100,000 bars).

**Import (click → dialog text "Imported N bars, quarantined 0"):**

| Import | `--disable-gpu` run | `--gpu` run | Result text |
|---|---|---|---|
| 10k CSV rows, no studies | 136 ms | 161 ms | `Imported 10000 bars, quarantined 0` |
| 100k CSV rows, SMA + RSI on chart | 452 ms | 623 ms | `Imported 100000 bars, quarantined 0` |

(Note: importing on a live venue pane keeps appending that venue's live bars into the imported series — filed as #248, not a performance issue.)

**Frame pacing** (`--disable-gpu` run; rAF deltas in ms; busy = main-thread `TaskDuration` ÷ wall):

| Scenario | Interaction | Frames / wall | fps | rAF p50 / p95 / p99 / max | Busy | Main-thread task |
|---|---|---|---|---|---|---|
| 10k bars, no indicators | idle 1.5 s | 90 / 1504 ms | 59.9 | 16.70 / 16.75 / 16.80 / 16.80 | 4.7% | 71 ms |
| | pan drag 3 s | 177 / 3078 ms | 57.5 | 16.70 / 16.80 / 33.32 / 33.40 | 35.6% | 1096 ms |
| | wheel zoom 2.5 s | 152 / 2537 ms | 59.9 | 16.70 / 16.70 / 16.80 / 16.80 | 11.8% | 299 ms |
| | hover 2 s | 121 / 2014 ms | 60.1 | 16.70 / 16.80 / 16.80 / 16.80 | 12.3% | 248 ms |
| 10k bars + SMA + RSI | pan drag 3 s | 174 / 3032 ms | 57.4 | 16.70 / 16.80 / 33.33 / 33.40 | 32.7% | 990 ms |
| | wheel zoom 2.5 s | 152 / 2547 ms | 59.7 | 16.70 / 16.75 / 16.80 / 16.80 | 13.9% | 354 ms |
| | hover 2 s | 120 / 2028 ms | 59.2 | 16.70 / 16.70 / 16.80 / 33.30 | 12.5% | 253 ms |
| 100k bars + SMA + RSI | pan drag 3 s | 161 / 3054 ms | 52.7 | 16.70 / **33.30** / 33.40 / 33.40 | 35.2% | 1074 ms |
| | wheel zoom 2.5 s | 152 / 2567 ms | 59.2 | 16.70 / 16.80 / 24.88 / 33.40 | 15.3% | 392 ms |
| | hover 2 s | 114 / 2023 ms | 56.3 | 16.70 / **33.30** / 33.39 / 33.40 | 16.8% | 340 ms |

**Frame pacing, GPU run** (`node docs/research/probes/probe3-final.mjs --gpu`, no `--disable-gpu`, Radeon RX 570 host, same scenarios):

| Scenario | Interaction | Frames / wall | fps | rAF p50 / p95 / p99 / max | Busy | Main-thread task |
|---|---|---|---|---|---|---|
| 10k bars, no indicators | idle | 90 / 1503 ms | 59.9 | 16.70 / 16.80 / 16.90 / 16.90 | 4.1% | 61 ms |
| | pan 3 s | 181 / 3031 ms | 59.7 | 16.70 / 16.80 / 16.80 / 16.90 | 28.8% | 873 ms |
| | zoom | 152 / 2549 ms | 59.6 | 16.70 / 16.80 / 16.80 / 16.90 | 9.9% | 253 ms |
| | hover | 120 / 2008 ms | 59.8 | 16.70 / 16.80 / 16.80 / 16.90 | 11.7% | 235 ms |
| 10k + SMA + RSI | pan 3 s | 179 / 3065 ms | 58.4 | 16.70 / 16.80 / 20.49 / 66.80 | 41.1% | 1259 ms |
| | zoom | 151 / 2540 ms | 59.5 | 16.70 / 16.80 / 16.85 / 17.10 | 9.1% | 232 ms |
| | hover | 123 / 2051 ms | 60.0 | 16.70 / 16.80 / 16.80 / 16.90 | 13.1% | 269 ms |
| 100k + SMA + RSI | pan 3 s | 214 / 3353 ms | 63.8 | 16.70 / 16.90 / 17.00 / 17.10 | 15.5% | 519 ms |
| | zoom | 156 / 2591 ms | 60.2 | 16.70 / 16.80 / 16.90 / 17.00 | 10.0% | 260 ms |
| | hover | 124 / 2040 ms | 60.8 | 16.70 / 16.80 / 16.90 / 17.00 | 12.8% | 261 ms |

Reading the numbers:

- At 10k bars the renderer keeps the 60 Hz rAF cadence (p50 16.7 ms) during pan/zoom/hover; the `--disable-gpu` pan shows occasional one-frame misses (p99 33.3 ms, 57.5 fps) and the main thread is ~33–36% busy while dragging. The GPU launch reduces main-thread task time to ~29% and removes the 33 ms misses at 10k bars in this single run.
- At 100k bars the `--disable-gpu` launch misses about half the frames during pan (p95 33.3 ms, 52.7 fps) at the same ~35% main-thread busy; the GPU launch holds 16.9 ms p95 in this run. Both are single 3-second samples; scheduler noise on this 6-core host is visible (10k + SMA + RSI GPU pan has max 66.8 ms while its p99 is 20.5 ms).
- The GPU 100k row reports 63.8 fps: average rAF delta implied by frame count/wall (15.7 ms) is slightly below the 16.7 ms median; with a virtual display and no vsync-locked compositor this is likely clock/compositor variance rather than a real >60 Hz presentation rate. Treat fps as approximate (±5%) and prefer the rAF percentiles.
- The frame-paced numbers are for the baseline v0.3.1 renderer that still has the accuracy bugs in #230 (squeezed candles / drift at some zoom levels) — they describe performance, not correctness.

## 3. Before / after table (fill in after fixes land)

Baseline column is v0.3.1 @ `ad44ef5c` (2027-01-02). After = same host/probes on the fixed commit; run each command 2–3 times and report the range/median.

| Metric | Baseline (2027-01-02) | After | Target / budget |
|---|---|---|---|
| `targets.mjs` 10k bars + 5 studies + 50 drawings, p50 / p95 / p99 / max | 1.19 / 1.62 / 8.67 / 11.89 ms | TBD | p95 ≤ 16.7 ms CPU submission |
| `targets.mjs` in-process history cached / uncached | 8.53 / 10.66 ms | TBD | < 500 ms cached, < 2 s uncached |
| Cold start: history shown / `FEED · LIVE` (median of 3) | 1016 / 1269 ms | TBD | — (record only) |
| Warm start: history shown / `FEED · LIVE` (median of 3) | 562 / 847 ms | TBD | — (record only) |
| Switch uncached (ETHUSDT 1m): history / live again | 87.1 / 363.2 ms | TBD | — (record only) |
| Switch cached (BTCUSDT 1m): history / live again | 16.5 / 268.6 ms | TBD | — (record only) |
| REST history 500 bars per venue (1m–1D) | Binance 81–422, Bybit 79–242, OKX 154–394 (300 bars), Coinbase 340–512 (350 bars), Kraken 292–532; Hyperliquid 422; Deribit 400 | TBD | ≥ 500 bars for all 7 venues (#229) |
| CSV import 10k / 100k rows | 136 / 452 ms | TBD | — (record only) |
| Running app pan, 10k bars (`--disable-gpu`): fps / rAF p99 / busy | 57.5 fps / 33.3 ms / 35.6% | TBD | hold 60 Hz rAF (p95 ≤ 16.7 ms) |
| Running app pan, 10k bars + SMA + RSI (`--disable-gpu`): fps / p99 / busy | 57.4 fps / 33.3 ms / 32.7% | TBD | hold 60 Hz rAF |
| Running app pan, 100k bars + SMA + RSI (`--disable-gpu`): fps / p95 / busy | 52.7 fps / 33.3 ms / 35.2% | TBD | — (record only; 100k is beyond the 10k tier) |
| Live message-to-screen p95 (mock E2E, 10k+ bars) | existing: 62.3–70.1 ms packaged | TBD | < 100 ms p95 |

## 4. Could not be measured / honest limitations

- **Hardware compositor presentation and vsync** — rAF cadence is frame commit, not scan-out; Chromium `DrawFrame`/`PresentFrame` tracing and GPU-synced frame-time budgets were not run. The `--gpu` rows use the host GPU but still measure rAF.
- **Exchange → screen** — venue event timestamps are not propagated; `exchangeToScreen.available === false` (see `docs/latency.md`).
- **Network variance** — public Binance/Bybit/OKX/Coinbase/Kraken endpoints on one host/network on 2027-01-02; single samples for switches and REST cells. Not a controlled network benchmark.
- **Other venues in the running app** — only Binance BTCUSDT/ETHUSDT/SOLUSDT 1m were driven through the UI. Other venues/timeframes were measured at the adapter REST layer only; live WS and UI loading for them were not re-measured here (see `docs/latency.md` existing live probe).
- **In-app 10k bars + 5 studies + 50 drawings** — the app measurement has at most 2 studies and 0 drawings; the heavier combination exists only in the `MockDrawContext` harness, which excludes real Canvas2D rasterisation.
- **4-chart layout frame pacing** — not measured (baseline also has the multi-pane live-feed defect #245). Only time to create 4 pane elements was recorded: 1606 ms (`clicks-probe`).
- **Packaged exe** — all running-app numbers are from `electron .` on the built dev tree in this worktree; the packaged `release/win-unpacked/O-Chart.exe` was not rebuilt or measured for this note.
- **Memory / long-session stability** — not measured.
- **Hover loop rate** — hover uses one pointer move every ~15 ms (Playwright + Windows timer granularity), not a fixed 60 Hz injection; treat hover fps as approximate.
- **Clock skew between Node and renderer** — fps is computed from Node wall time and rAF deltas from the page clock; small (~5%) discrepancies are expected (see GPU 100k row).

## 5. Reproduction snippets

The untracked probes are in `docs/research/probes/` and their raw outputs in `bench/out/` (see `README.md`). The essential parts:

```js
// rAF sampler + main-thread task time (per interaction window)
await page.evaluate(() => {
  window.__rafProbe = { on: false, deltas: [], last: 0 };
  const tick = (t) => { const p = window.__rafProbe; if (p.on) { if (p.last) p.deltas.push(t - p.last); p.last = t; } requestAnimationFrame(tick); };
  requestAnimationFrame(tick);
});
const cdp = await page.context().newCDPSession(page);
await cdp.send('Performance.enable');
const m0 = Object.fromEntries((await cdp.send('Performance.getMetrics')).metrics.map((m) => [m.name, m.value]));
await page.evaluate(() => { const p = window.__rafProbe; p.deltas = []; p.last = 0; p.on = true; });
// ... perform the drag / wheel / hover ...
await page.evaluate(() => { window.__rafProbe.on = false; });
const deltas = await page.evaluate(() => window.__rafProbe.deltas.slice());
// TaskDuration is in seconds; busy% = (m1.TaskDuration - m0.TaskDuration) * 1000 / wallMs * 100

// CSV import through the real dialog path with the native file picker stubbed in main:
await app.evaluate(({ dialog }, filePath) => { dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [filePath] }); }, csvPath);
// then: More tools -> Import / export CSV, JSON and workspace -> "Import CSV / JSON bars"
// wait for the card text to match /Imported \d+ bars/

// Cold/warm start: fresh --user-data-dir profile per cold run, relaunch the same dir for warm.
const app = await electron.launch({ args: ['.', '--disable-gpu', '--user-data-dir=' + dir], cwd: appDir, env: cleanEnv });
// timestamps from electron.launch to: window.ochart, canvas, status OHLC "C <number>", ".ochart-feed-chip" text LIVE
```
