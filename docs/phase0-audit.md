# Phase 0 Audit: Low-Latency Data and TradingView Feature Parity

> Baseline: `main` @ `970bdd2` (Electron 45.8.3 + strict TypeScript, `0.2.0`), audited 2027-01-02.
> This document is the Phase 0 deliverable required before feature code. Numbers are measured on the
> reference machine (AMD Ryzen 5 2600, 12 logical cores, 11.93 GiB, Windows 10 Pro 19045, Node v26.4.0).
> Public TradingView documentation was used for the behavioural checklist; no TradingView code, assets,
> branding or private APIs were used.

## 1. Architecture summary

See [ARCHITECTURE.md](ARCHITECTURE.md) for the process model and module boundaries. In brief:

- **Main process** (`src/main/`) owns the window, CSP (`src/main/security.ts:4-23`), host allowlist
  (`security.ts:26-52`), validated IPC (`ipc.ts`), outbound REST/WS sockets (`ipc.ts:68-122`) and
  atomic workspace persistence (`ipc.ts:142-173`).
- **Renderer** (`src/renderer/`) runs `sandbox: true`, `contextIsolation: true`, `nodeIntegration: false`;
  all market-data access goes through the frozen `OChartBridge` (`src/main/preload.ts:4-30`).
- **Renderer-side modules:** `src/data/` (adapters, normalization, aggregation, `SeriesStore`, `LiveFeed`,
  gap recovery), `src/chart/` (Canvas2D renderer, viewport, scales, envelope pyramid, data-space drawings),
  `src/ui/` (dark shell, toolbar, drawing rail, layout grid, watchlist, dialogs, shortcuts),
  `src/indicators/` (9 built-ins + QuickJS/Pyodide WASM script runtimes).
- **Data path:** main fetches REST history and opens WSS; renderer parses payloads, maintains closed
  history and a separate forming bar, coalesces updates in `LiveFeed.queueBar` (16 ms timer), commits
  through `applyLiveBar` -> `requestAnimationFrame(commitLive)` -> `ChartControllerImpl.setBars` ->
  `ChartRenderer.render` (static history + overlay canvases).
- **Important corrections to current docs:** `docs/ARCHITECTURE.md:41-42` and `docs/PLAN.md:36,81`
  claim heavy parsing/aggregation and script execution run off the UI thread and that forming-bar
  updates avoid copying the full series. In this build JSON parsing, normalization, aggregation and
  gap backfill run **synchronously on the renderer UI thread**
  (`src/data/adapters/support.ts:225-273`, `src/data/LiveFeed.ts:278-305`), `ChartControllerImpl.setBars`
  copies the full bar array (`src/chart/controller.ts:110-124`), and worker entry points exist
  (`src/indicators/quickjs-worker.ts`, `python-worker.ts`) but `src/renderer/index.ts:13` calls
  `createIndicatorService()` with no worker wiring (so QuickJS WASM runs on the UI thread and the
  Python runtime is not registered at all, `src/indicators/index.ts:50-51`). The 24 h local bar cache
  described in the legacy audit at `docs/PLAN.md:8` is also not implemented.

## 2. Current data path for each source

Common to all seven live venues (`src/data/adapters/support.ts`): `BridgeVenueAdapter` wraps
`OChartBridge.fetchJson` / `openSocket`, sends the venue subscription messages on `OPEN`, parses every
`net:socket:message` on the renderer UI thread, and calls `LiveFeed.queueBar`. `LiveFeed`
(`src/data/LiveFeed.ts:44-54,142-294`) deduplicates by bucket time in a `pending` map, sorts out-of-order
messages, upserts forming bars into `SeriesStore` (`src/data/series.ts:47-96`), detects gaps by REST
refetch on reconnect/stale/delayed, and backs off 250->500->1000->2000->4000->5000 ms with
`maxReconnects = 8`. There is **no WS ping/pong keepalive**, **no subscription ACK validation**, and
`checkStale` (500 ms interval, `staleMs = 15_000`) does not trigger a reconnect on a half-open socket.

| Source | REST history | WS live subscription | Forming candle built from | Local cache |
|---|---|---|---|---|
| Binance (`src/data/adapters/binance.ts:9-144`) | `GET data-api.binance.vision/api/v3/klines`, positional rows, limit<=1000 | `wss://data-stream.binance.vision/ws/<sym>@kline_<native>` / `@aggTrade` | kline `k.x` close flag; `LiveBarAggregator` if target>native | none |
| Bybit (`src/data/adapters/bybit.ts:9-181`) | `GET api.bybit.com/v5/market/kline?category=spot`, newest-first | `wss://stream.bybit.com/v5/public/spot`, `kline.<native>.<sym>` / `publicTrade.<sym>` | kline `confirm` flag | none |
| OKX (`src/data/adapters/okx.ts:9-172`) | `GET www.okx.com/api/v5/market/candles` or `history-candles` | `wss://ws.okx.com/ws/v5/business`, `candle<code>` / trades on `/ws/v5/public` | `confirm === '1'` | none |
| Coinbase (`src/data/adapters/coinbase.ts:9-181`) | `GET api.coinbase.com/api/v3/brokerage/market/products/<sym>/candles` | `wss://advanced-trade-ws.coinbase.com`, `candles` / `market_trades` | every WS candle forced `forming: true` (`:124`) | none |
| Kraken (`src/data/adapters/kraken.ts:9-203`) | `GET api.kraken.com/0/public/OHLC`, seconds interval | `wss://ws.kraken.com/v2`, `ohlc` / `trade` | every WS candle forced `forming: true` (`:203`) | none |
| Hyperliquid (`src/data/adapters/hyperliquid.ts:9-143`) | `POST api.hyperliquid.xyz/info`, `candleSnapshot` | `wss://api.hyperliquid.xyz/ws`, `candle` / `trades` | every WS candle forced `forming: true` (`:90`); `capabilities.trades = false` | none |
| Deribit (`src/data/adapters/deribit.ts:9-186`) | `GET www.deribit.com/api/v2/public/get_tradingview_chart_data` | `wss://www.deribit.com/ws/api/v2`, `chart.trades.<sym>.<native>` (candle channel) / `trades.<sym>` | every WS candle forced `forming: true` (`:186`) | none |
| DEMO (`src/data/adapters/demo.ts:9-154`) | deterministic `generateDemoBars` | none; renderer `setInterval` 250 ms forming bar + 1 s synthetic trades | synthetic timer | in-memory |
| CSV/JSON import (`src/data/adapters/catalog.ts:43-189`) | pure `parseCsvImport`/`parseJsonImport` -> `buildBars` (32 MiB, 200k rows) | none | n/a | no UI/IPC entry point |

**Critical finding for Phase 1:** `BridgeVenueAdapter.subscribeBars` (`support.ts:257-274`) always chooses
the **kline/candle channel** when `capabilities.bars` is true and `nativeInterval(timeframe) !== null`.
Trade parsers and trade channels exist in every venue spec but are only used for timeframes with no native
interval (ticks, seconds on 1m-min venues). Therefore forming candles on `1m`+ are updated at native
candle cadence, not at trade cadence. Four venues also force `forming: true` on every candle, delaying
closed-bar finalisation by up to one interval.

Other latency defects: `loadPaneData` fetches history (`src/ui/shell.ts:294`) and then `LiveFeed.start`
clears its store and fetches the **same history again** (`src/data/index.ts:48-49`, `LiveFeed.ts:92,97-105`)
before opening the WS; every live commit calls `setBars` which copies the full bar array (up to
`MAX_BARS = 200000`), clears `EnvelopeCache`, invalidates renderer caches and repaints the full static
canvas (`controller.ts:110-124`, `renderer.ts:44-98`); the 16 ms coalescing timer plus rAF adds ~16-33 ms
of fixed latency on this Windows host.

## 3. Baseline latency measurements

Reproducible harness (committed in this PR): `bench/latency/baseline.mjs` + `bench/latency/report.md` / `report.json`
(`npx esbuild tests/chart/mock-canvas.ts --bundle --format=esm --platform=neutral --outfile=bench/latency/mock-canvas.mjs`
then `node bench/latency/baseline.mjs`). 25 warmup + 1000 measured iterations per cell, 56 venue x
timeframe cells using synthetic `fixtures/providers/<venue>/*` payloads and 500 fixture-derived history bars.

**Measured path:** t0 = raw fixture WS JSON string delivered to renderer `onSocketMessage` (after IPC) ->
`BridgeVenueAdapter` parse / `LiveBarAggregator` -> `LiveFeed` coalesce + `SeriesStore.upsertForming` ->
`applyLiveBar` -> controller-equivalent `setBars` (bar array copy + envelope clear + `refitPrice`) ->
`ChartRenderer.render` on `MockDrawContext`. Excluded: main-process WS receive, IPC transit, rAF
scheduling, real Canvas2D rasterisation/compositor, DOM panel updates, indicator computation.

### 3.1 In-process pipeline (coalesce wait removed to expose CPU work)

p50 / p95 (ms); full p99/max and per-stage breakdown in `bench/latency/report.md`.

| Venue | 1s | 1m | 5m | 1h | 1D | 1W | 1M | 1T (trade-aggregated) |
|---|---|---|---|---|---|---|---|---|
| Binance | 0.048 / 0.085 | 0.036 / 0.054 | 0.036 / 0.063 | 0.034 / 0.055 | 0.034 / 0.039 | 0.042 / 0.065 | 0.022 / 0.044 | 0.113 / 0.154 |
| Bybit | 0.037 / 0.054 | 0.035 / 0.056 | 0.033 / 0.055 | 0.032 / 0.042 | 0.032 / 0.034 | 0.033 / 0.038 | 0.017 / 0.024 | 0.110 / 0.172 |
| OKX | 0.030 / 0.038 | 0.031 / 0.041 | 0.029 / 0.051 | 0.030 / 0.046 | 0.029 / 0.033 | 0.031 / 0.046 | 0.019 / 0.033 | 0.096 / 0.141 |
| Coinbase | 0.032 / 0.047 | 0.035 / 0.053 | 0.032 / 0.055 | 0.031 / 0.042 | 0.032 / 0.037 | 0.033 / 0.039 | 0.020 / 0.027 | 0.123 / 0.199 |
| Kraken | 0.033 / 0.045 | 0.034 / 0.046 | 0.031 / 0.036 | 0.031 / 0.044 | 0.031 / 0.051 | 0.032 / 0.043 | 0.019 / 0.032 | 0.109 / 0.142 |
| Hyperliquid | 0.017 / 0.026 | 0.014 / 0.024 | 0.012 / 0.014 | 0.012 / 0.020 | 0.012 / 0.014 | 0.013 / 0.016 | 0.013 / 0.026 | 0.070 / 0.112 |
| Deribit | 0.031 / 0.036 | 0.029 / 0.049 | 0.028 / 0.035 | 0.034 / 0.040 | 0.028 / 0.033 | 0.031 / 0.051 | 0.017 / 0.020 | 0.096 / 0.125 |

Render-frame draw-call submission: 0.003-0.021 ms p50, 0.003-0.037 ms p95 (MockDrawContext, ~58 ops/frame).

### 3.2 App default coalescing (`coalesceMs = 16`), 1m, all 7 venues

| Venue | p50 | p95 | p99 | max |
|---|---|---|---|---|
| Binance | 30.810 | 31.895 | 31.999 | 32.201 |
| Bybit | 30.816 | 31.869 | 32.002 | 32.132 |
| OKX | 30.827 | 31.841 | 31.980 | 32.064 |
| Coinbase | 30.775 | 31.509 | 31.938 | 32.053 |
| Kraken | 30.809 | 31.805 | 31.970 | 32.227 |
| Hyperliquid | 30.758 | 31.583 | 31.947 | 32.064 |
| Deribit | 30.720 | 31.864 | 31.958 | 32.090 |

Windows timer granularity on this host is ~15.98 ms, so `setTimeout(16)` takes ~30.8 ms; the shell then
defers the chart commit by one `requestAnimationFrame` (~16.7 ms). Under continuous traffic, messages are
batched, but the fixed timer/rAF chain dominates single-message latency and leaves no headroom under the
100 ms p95 target with 100k bars or indicator work.

### 3.3 Live public keyless probes (read-only, <=4.5 s each)

| Venue | REST ms | WS open ms | First candle ms | Note |
|---|---|---|---|---|
| Binance | 333.4 | 476.8 | 1472.1 | ok |
| Bybit | 199.3 | 440.5 | 542.6 | ok |
| OKX | 305.0 | 631.9 | 761.5 | ok |
| Coinbase | 574.6 | 1332.2 | 1612.2 | ok |
| Kraken | 270.3 | - | timeout | no first candle within 4.5 s |
| Hyperliquid | HTTP 422 | 204.3 | 939.3 | `candleSnapshot` request payload rejected |
| Deribit | HTTP 400 | - | timeout | `Invalid params`; WS no candle within 4.5 s |

**Exchange-to-screen estimate** (live WS first candle + in-process pipeline p50; excludes IPC, rAF and
compositor): Bybit 542.7 ms, OKX 761.5 ms, Hyperliquid 939.3 ms, Binance 1472.1 ms, Coinbase 1612.3 ms
(+30.8 ms each with app-default coalescing). These are **estimates**, not a full running-app measurement.
A true end-to-end `message received -> screen` / `exchange -> screen` measurement requires timestamp hooks
at `src/main/ipc.ts:106-113`, `LiveFeed.onBar` and `commitLive` plus CDP frame-presentation tracing.

### 3.4 Legacy comparison (Rust app, tag `legacy-rust`)

Documented on the reference machine in `legacy-rust:docs/benchmarks.md`: receipt -> state frame p95
2.6-5.4 ms and receipt -> draw frame p95 3.4-6.0 ms on a mock loopback with 80 forming ticks; 100k-bar
frame p95 6.5-8.0 ms; real exchange/server send timestamps were not observable. The Electron rewrite has
not yet recovered the legacy trade-derived forming candle, disk history cache, parallel WS start, or
per-frame incremental commit, so the new app is currently slower to first paint and coarser on live
low-timeframe updates.

## 4. TradingView parity feature checklist

Statuses: **done** = implemented and wired in the running app; **partial** = core exists but unwired,
reduced or broken; **missing** = no code path. TradingView public docs give 20+ chart types, 30+
timeframe presets + custom intervals + favourites, 110+ drawing tools, 400+ built-in indicators and
strategies, Pine Script v5/v6 cloud runtime, multi-chart layouts, alerts and bar replay.

> **Phase 2E integration update (2027-01-02, issue #204):** the tables below were refreshed from the
> baseline audit after Phase 2A–2E landed. Baseline sections 1–3 and 5–6 are unchanged; line numbers
> in the original evidence column referred to `970bdd2` and are replaced by module paths.

### 4.1 Chart types

| Item | Status | Evidence |
|---|---|---|
| Candles, hollow candles, OHLC bars, Line, Area, Heikin Ashi | done | `src/shared/types.ts` (`ChartType`), `src/ui/toolbar.ts` (`TYPE_LABELS`), `src/ui/workspace.ts` (`CHART_TYPES`), `src/chart/renderer.ts` |
| Updown bars / baseline / step / Renko / Kagi / P&F / volume profile | missing | not implemented |
| Volume lane | partial | `src/chart/renderer.ts`, fixed 20% height; no volume MA or dedicated scale |
| Bar spacing | done | context-menu presets (4/8/12/20 px) and `appearance.json` persistence; `ChartControllerImpl.setBarSpacing` |

### 4.2 Timeframes

| Item | Status | Evidence |
|---|---|---|
| Seconds, minutes, hours, days, weeks, months (30 presets) | done | `src/ui/timeframes.ts`, `src/data/timeframes.ts` |
| Custom intervals | partial | UI allows <=1000 of any unit; data caps 45s/45m/4h/365D/52W/12M |
| Tick (`1T`-`1000T`) | partial | history aggregation in `src/data/aggregation.ts`; live trade-derived forming bars for supported venues |
| Range bars (`1R`-`1000R`) | done | `RangeTimeframe`, parser, presets, favourites and toolbar range menu wired to `LiveRangeAggregator` over venue trade streams (#212); forming/closed separation, `minTick` propagation and persistence covered by unit + E2E tests |
| Favourites / starred intervals | done | `src/ui/timeframes.ts` (`loadFavouriteTimeframes`, `saveFavouriteTimeframes`, `toggleFavouriteTimeframe`) + toolbar ★ menu |
| Session alignment / timezone selector | partial | view-only IANA timezone selector via context menu and status bar; no session alignment |

### 4.3 Toolbars and menus

| Item | Status | Evidence |
|---|---|---|
| Top toolbar, dropdown menus, right watchlist/object tree, symbol search | done | `src/ui/toolbar.ts`, `popovers.ts`, `right-panel.ts` |
| Left drawing rail | done | `src/ui/drawing-rail.ts` and `src/chart/drawings.ts` share the 24 canonical tool IDs |
| Chart settings dialog | done | `showGrid`, `crosshairMode`, `scaleMode`, auto/invert applied across panes via `ChartControllerImpl.setAppearance` |
| Context menus (chart, axis, drawing, study, watchlist) | done | `createChartContextMenu` mounted per pane via `src/ui/shell.ts` with `hitTest` delegated to `ChartController.hitTestAt` (`src/chart/controller.ts`): visible drawings in z-order (hidden skipped, locked selectable) and oscillator study panes; chart/price-axis/time-axis targets and right-panel actions unchanged (#213) |

### 4.4 Core interactions

| Item | Status | Evidence |
|---|---|---|
| Pan, cursor-anchored zoom, auto-scale, price scale modes (regular/log/percent/indexed/invert) | done | `src/chart/controller.ts`, `viewport.ts`, `scales.ts` |
| Crosshair + axis labels + status OHLC | done | `ChartControllerImpl.setLocalHoverListener` drives status OHLC regardless of crosshair sync; no hover tooltips |
| OHLC snap / magnet mode | done | 3-mode rail cycle (`off`/`weak`/`strong`) -> `setMagnet`, `constrainAnchor` for creation and drag, Shift constraint and crosshair magnet |
| Drag price/time scale, double-click reset | done | pointer drags and double-click reset in `src/chart/controller.ts` |
| Synced crosshair / shortcuts | done | `Ctrl+Alt+Y` and context-menu toggle; `reset-scales`, `toggle-grid`, `toggle-sync`, `crosshair-magnet` wired in `src/ui/shell.ts` |

### 4.5 Drawing tools

| Item | Status | Evidence |
|---|---|---|
| Selectable, draggable, persistent data-space anchors + object tree | done | `src/chart/drawings.ts`, `src/ui/right-panel.ts`, `src/ui/shell.ts` |
| Concrete engine tools (24 of ~110 TradingView / 102 legacy) | partial | canonical 24-tool catalogue in `src/chart/drawings.ts`; remaining TradingView tools unimplemented |
| Style editing / delete / lock / hide | done | `DrawingStore` mutations (`mutateDrawing`, `removeDrawing`, `toggleLock`, `toggleHidden`, `reorder`, `cloneDrawing`) exposed on `ChartController`, preserving undo |
| Magnets / undo-redo | done | 3-mode magnet, Shift constraints and undo history survive store-aware edits |
| Groups, favourites toolbar, clone/copy/paste, Shift constraints, per-interval visibility | partial | clone, Shift constraints and object group headers exist; drawing groups/favourites, paste and per-interval visibility unimplemented |

### 4.6 Built-in and custom indicators

| Item | Status | Evidence |
|---|---|---|
| 9 built-ins (SMA, EMA, VWAP, Bollinger, RSI, MACD, ATR, Stochastic, Volume) | done | `src/indicators/builtins.ts` |
| Editable inputs and styles | done | `createIndicatorSettingsEditor` + `resolveIndicatorConfiguration` / `normalizeIndicatorStyles`; `style.<key>` colours reach plots; post-add editing from Active tab |
| Separate oscillator panes | done | `computeStudyPanes` / `studyPaneRects` + `ChartControllerImpl.setStudyPanes` and scaled lanes in `src/chart/renderer.ts` |
| Custom API + WASM sandbox (JS/TS, Pine v5 subset, Python) | done | `bootstrapIndicatorService` probes the Web Worker and registers all runtimes, with main-thread sandbox fallback |
| Script editor + active list | done | `src/ui/dialogs.ts`, `src/ui/shell.ts` |
| Script persistence / reload / edit / error surfacing | done | `restoreScripts`, `persistScript`, `deleteScript`, `getScriptSource`, Active tab Edit source / Recompile / Delete; `computeResult` errors surfaced via `formatScriptError(toScriptError(...))` |

### 4.7 Layouts and saved settings

| Item | Status | Evidence |
|---|---|---|
| 1/2-v/2-h/4 layouts, splitters, maximize, watchlist, workspace v1 journal + atomic snapshot | done | `src/ui/layout.ts`, `src/ui/shell.ts`, `src/main/ipc.ts`, `src/ui/workspace.ts` |
| Linked crosshair | done | `appearance.syncCrosshair` + `layout.syncCrosshair` toggle via shortcut and context menu |
| Linked symbols/timeframes, persisted split ratios | done | `applyLinkedSymbol`, `applyLinkedTimeframe`, `normalizeSplitRatios`, `updateLayoutSplit` in `src/ui/feature-dialogs.ts`; `layout-links.json` sidecar |
| Appearance preferences | partial | `appearance.json` applied across panes via `setAppearance`; workspace preference flags still unused |
| Quarantine warning / migrations | done | v0->v1 migration and `workspace:status` quarantine warning surfaced in `.ochart-quarantine-warning` |
| CSV/JSON import + workspace import/export UI | done | `createImportExportDialog` + additive `readImportFile` / `writeExportFile` bridge methods |
| Alerts / signed webhooks / bar replay | done | `createAlertsDialog` with strict 8-channel `alertInvoke` allowlist; `alerts:evaluate` on closed bars with `{venue,symbol,timeframe}`; `createReplayDialog` + `ReplayScheduler` / `ReplayView` |

### 4.8 Honest blocked / remaining gaps

- Range-bar live aggregation: resolved in #212 via `LiveRangeAggregator` fed by trade streams; trade-gap recovery after a disconnect remains a documented follow-up (bar history is not silently rewritten).
- Context-menu drawing/study hit-testing: resolved in #213 via `ChartController.hitTestAt` wired into `contextMenuCallbacks`; overlay study plot proximity is still scope-limited to study pane rects because `this.plots` lacks a plot-to-studyId mapping.
- Drawing groups/favourites, copy/paste and per-interval visibility; hover tooltips; volume MA; session alignment; additional chart styles (updown/baseline/step/Renko/Kagi/P&F/volume profile) remain unimplemented.
- CSV/JSON parsing and script execution still run on the renderer UI thread / main-thread sandbox fallback where worker probing fails; full worker offload remains a performance follow-up.
- Running-app GPU frame-time sign-off at 100k bars and the manual M9 checks listed in `AGENTS.md` remain owner-gated.

## 5. Charting engine recommendation

**Recommendation: keep and extend O-Chart's own Canvas2D engine** (`src/chart/`), as decided in
`docs/PLAN.md §3`. Comparison from public documentation (URLs in `docs/PLAN.md §3` and TradingView /
Lightweight Charts / KLineChart docs):

| Criterion | Own Canvas2D | TradingView Lightweight Charts 5.4 | KLineChart 10.1 |
|---|---|---|---|
| Licence / attribution | Own AGPL-3.0-only code; independent O-Chart brand | Apache-2.0 with **mandatory** TradingView attribution notice + link | Apache-2.0; `NOTICE` propagates TradingView Lightweight Charts credit (§4(d)) |
| Series / chart types | 5 wired + volume; full control | 6 series; no Heikin Ashi or price-based types | Candles, area, line, multi-pane |
| Built-in indicators | 9 + 3 script languages via one plugin API | none (DIY) | 27, host-JS `calc` |
| Interactive drawings | 11 wired, data-space + persistence | **none**; plugins/primitives only | 16 overlays |
| Sandboxed custom scripts | QuickJS/Pyodide WASM worker, ADR 0005 | none provided | none; host JS |
| 100k/60 fps evidence | Design + local benchmark: 100k pan/zoom p95 median 2.43 ms (`tests/chart/benchmark.test.ts`, mock canvas); running-app GPU acceptance still pending | v5.1 opt-in conflation; no published 100k/60 fps benchmark | ~50 kB gzip, "thousands of bars"; no published 100k/60 fps benchmark |
| Effort to TradingView parity | Incremental on owned state model | Must build all drawings, indicators, toolbar, layout, sandbox anyway + attribution | Still needs ~95 drawings, WASM sandbox, UI shell, NOTICE compliance |

Neither library removes the main parity work, both add a TradingView attribution obligation that conflicts
with an independent O-Chart identity, and neither provides a sandboxed script runtime compatible with
ADR 0005. Our renderer already implements the same zoomed-out strategy as Lightweight Charts' conflation
(visible-range culling + per-pixel min/max envelope pyramid) with split static/overlay canvases. The
honest caveat is that running-app GPU frame-time acceptance at 100k bars is not yet signed off.

## 6. Gap-closure plan

Phase 1 (latency, highest priority) and Phase 2 (parity, in the requested order) are tracked as GitHub
issues in milestone **Low-Latency & TradingView Parity 2027**, one branch/worktree/PR per issue, with
independent review and green gates before merge. The first four Phase 1 issues are:

1. Trade-derived forming candles, heartbeats, ACKs, unbounded capped-backoff reconnect.
2. Local disk bar cache, single REST fetch, parallel WS start.
3. Incremental forming-bar frame commit (no full array copy / envelope wipe) + off-UI-thread work.
4. Running-app latency instrumentation + Playwright <100 ms p95 message-to-screen check + live report.

Phase 2 follows: core interactions and context menus -> drawing catalogue and editing -> indicator
inputs/styles/panes/script persistence -> timeframes/import/alerts/replay.

**Completion status (2027-01-02):** all 15 Phase 0/1/2 issues (#178, #180-#187, #192, #193, #200, #202, #204, #206) are closed through 15 merged PRs (#179, #188-#191, #194-#199, #201, #203, #205, #207); 0 open issues, 0 open PRs and 0 stray topic branches. See [latency.md](latency.md) for final measured numbers and §4.8 above for the honest remaining gaps. The charting-engine recommendation to keep O-Chart's own Canvas2D renderer stands.
