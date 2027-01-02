# O-Chart 0.3.0 Improvement Run — Design and Performance Evidence

Hardware: AMD Ryzen 5 2600 (6 cores / 12 threads), 11.93 GiB RAM, Windows 10 Pro 22H2 x64.
Run date: 2027-01-02. All numbers are real command outputs from this machine unless marked otherwise.

## 1. Qualitative review and design decisions

- **Heuristic review of the baseline screenshot** (`bench/out/baseline-1366.png`, packaged 0.2.0 at 1366x768): 13 visible top-bar buttons, a fixed right panel with no bottom strip, a quarantine warning block overflowing below the viewport and covering the status bar, and synthetic DEMO prices (~97) displayed under a `BTCUSDT · BINANCE` label with `FEED · LIVE`.
- **TradingView comparison**: kept familiar interaction patterns (toolbar, left drawing rail, right object tree, price/time scales, crosshair, candle countdown, grouped menus, keyboard shortcuts) without copying code, assets or branding; fixed the misleading feed state before adding UI depth.
- **Fidelity Active Trader Pro reference**: borrowed only dense dark multi-panel organisation (46 px top bar, 42 px drawing rail, resizable 1/2/4 chart grid, collapsible 268 px right panel, collapsible 180 px bottom activity strip, 26 px status bar). No order entry, account or news features. Full token/type/state contract in `docs/DESIGN.md`.
- **Autonomous decisions recorded in `docs/DESIGN.md`**: D-P3-1 dark-only and own branding; D-P3-2 bottom panel defaults collapsed (right expanded), both persisted; D-P3-3 frequent actions visible, occasional tools grouped in one More menu; D-P3-4 shared up/down semantics and categorical indicator palette. DOM↔Canvas token unification was completed in #224 via `chartThemeFromColors` (baseline divergence and resolution documented in `docs/DESIGN.md`).

## 2. Quantitative before/after

### Live update latency (running app, mock bridge, `tests/e2e/latency.spec.ts`, 10,500 bars)

Receipt in main-process WebSocket handler → main/renderer IPC → coalesce → `commitLive` rAF frame; `exchangeToScreen` is unavailable because bar time is a UTC bucket-open, not an exchange event timestamp.

| Timeframe | Baseline p50 / p95 (ms) | After p50 / p95 (ms) |
|---|---|---|
| 1s | 43.54 / 72.84 | 30.78 / 44.17 |
| 1m | 42.58 / 71.18 | 29.96 / 43.03 |
| 5m | 37.96 / 63.21 | 31.21 / 44.90 |

Baseline source: local `npx playwright test` run on `main` @ `b5527796` before changes (2027-01-02 17:59 local). After source: CI `check` job run 53282573678 latency spec log (the overall `check` job on that run failed a separate parity-integration step; the latency spec itself passed), corroborated by local `npx playwright test` p95 32.29–35.32 ms.

Target: live update on screen within 100 ms of app receipt. Baseline and after runs both met the 100 ms p95 target in the deterministic harness; hardware compositor/vsync presentation time is excluded.

### 60 fps pan/zoom with 10,000 candles, 5 built-in indicator plot sets and 50 drawings

`node bench/latency/targets.mjs` (400 pan/zoom frames, `MockDrawContext` CPU draw-call submission):

| Run | p50 | p95 | p99 | max | Budget 16.7 ms |
|---|---|---|---|---|---|
| 1 | 1.35 ms | 2.24 ms | 9.33 ms | 16.33 ms | met (CPU) |
| 2 | 1.24 ms | 1.69 ms | 8.35 ms | 13.59 ms | met (CPU) |

This measures draw-call submission only; real Canvas2D rasterisation and hardware compositor presentation are **not** measured.

### Symbol switch (in-process DataEngine + BarCache, 1,000 bars)

| Path | Measured | Target |
|---|---|---|
| Cached | 15.78 ms | < 500 ms |
| Uncached (synthetic local bridge) | 29.50 ms | < 2 s |

Excludes main-process IPC and WebSocket startup.

### Live venue and correctness checks

- `node bench/latency/live-probe.mjs` (2027-01-02 ~11:11 local): **7/7** keyless venues (Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit) received a first WebSocket message within 4.5 s; first-message latencies 463.39–2331.95 ms. As `docs/latency.md` notes, the first message may be an ack/heartbeat rather than a candle; this probe excludes Electron IPC, coalescing, rAF and compositor.
- Running app default pane after #208: `BTCUSDT · 1m`, `FEED · LIVE`, status OHLC `O 47190.56 H 47191.69 L 47190.56 C 47191.69` vs baseline synthetic ~97 under the same label.
- Quarantine strip at 1366x768 with 12 corrupt workspace reloads: height 28.8 px (<= 40 px), above the status bar, dismissible; status bar inside viewport.

### Responsive geometry (100% Windows scaling, Chromium DPR 1)

| Resolution | Horizontal overflow | Status bar in view | Chart canvas (collapsed bottom) |
|---|---|---|---|
| 1366 x 768 | none | yes | 1056 x 639 px |
| 1920 x 1080 | none | yes | 1610 x 951 px |
| 2560 x 1440 | none | yes | 2250 x 1311 px |

Canvas widths above exclude the 268 px right panel (measured with the bottom panel expanded; container width 1324/1878/2518 px). E2E additionally asserts both right and bottom panels expanded/collapsed across all three sizes. **125% and 150% Windows display scaling are not verified**: `--force-device-scale-factor` did not change Chromium's reported `devicePixelRatio` in this Electron build, so those cells remain open rather than claimed as passed.

## 3. Screenshots

- `bench/out/baseline-1366.png` — before (v0.2.0, 13 visible toolbar buttons, overflowing quarantine text, DEMO prices labeled BINANCE LIVE).
- `bench/out/final-1366.png` and `bench/out/final-1366-bottom.png` — after (grouped More menu, bounded dismissible quarantine strip, collapsible bottom panel, real BTCUSDT ~47,200 live).

## 4. Remaining unverified / blocked

- Windows 125%/150% OS display scaling, multi-monitor mixed DPI, GPU-synced frame-time budgets and clean-VM installer checks remain owner-gated manual M9 items.
- Hardware compositor presentation latency for live updates and pan/zoom is unmeasured (only CPU draw-call submission and receipt→commit rAF frame are measured).
- Trade-gap recovery after a disconnect for range bars and overlay study plot proximity hit-testing remain documented follow-ups.
- DOM↔Canvas token binding (#224): E2E verifies a custom chart background (`#123456`) appears in the Canvas2D pixel buffer, persists across reload, and returns to `#0b0f14` via Reset to defaults; volume alpha roles derive from the up/down colours in `chartThemeFromColors`.