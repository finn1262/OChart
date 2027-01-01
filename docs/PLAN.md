# OChart Electron + TypeScript Rebuild Plan

> Status: Phase 0 approved plan (2027-01-01). Supersedes the Rust/D3D11/D7 native-only decisions in the legacy local docs for this rebuild. Repository: https://github.com/finn1262/OChart.git. Legacy Rust state preserved at tag `legacy-rust` and branch `backup/legacy-rust`.
> 2027-01-02 audit of the current Electron + TS build: [phase0-audit.md](phase0-audit.md).

## 1. Audit of the legacy Rust app

- **Charting:** single Direct3D 11 renderer with four series kinds (`Candles`, `Ohlc`, `Line`, `Area`) plus a separate volume lane; 32 interval presets plus custom intervals (1s–45s, 1m–45m, 1h–4h, 1D–12M, 1T–1000T tick, 1R–1000R range), favourites, UTC-aligned bucket aggregation, forming/closed bar separation.
- **Data:** synthetic DEMO feed plus seven keyless crypto venues (Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit), REST history + WebSocket live, 5,481-symbol catalog, gap backfill, capped-backoff reconnect, 24 h local bar cache, CSV/JSON import and `.ochb` datasets.
- **Features:** nine studies (SMA, EMA, VWAP, Bollinger, RSI, MACD, ATR, Stochastic, Volume), 102 drawing tools, 1/2/4 chart layouts, watchlist, symbol search, alerts (bar-close price crosses, signed webhooks), bar replay, journal + atomic snapshot workspace with 200-step undo/redo.
- **Invariants to preserve:** UTC epoch-ms bar open times; strictly ascending unique finite OHLCV; forming never written into closed history; no lookahead; incremental indicator results equal batch within 1e-9; explicit feed states; corrupt records quarantined; UI thread never blocks on I/O or heavy compute.
- **Legacy benchmarks (reference machine):** 100k bars + 3 overlays p95 6.5–8.0 ms; display-list build 100k p50 0.212 ms; 4 panes × 10k p95 16.1 ms.

## 2. Product decisions for the rebuild

| Decision | Choice | Reason |
|---|---|---|
| Stack | Electron 45 + strict TypeScript, dark mode only | Cross-platform Windows/macOS/Linux from one codebase; matches owner directive |
| Repository | https://github.com/finn1262/OChart.git | Existing remote |
| Data sources | Keep the current ones: seven keyless crypto venues + DEMO + CSV/JSON import | No bundled keys/secrets; private local instance; no real venue data in fixtures (ADR 0004 policy retained) |
| Licence | AGPL-3.0-only | Preserves owner-approved D3 copyleft for the application; MIT/Apache-2.0/MPL-2.0 dependencies are compatible when redistributed with notices |
| Identity | O-Chart brand, own icon, dark palette, own text and inline SVG icons | No TradingView code, assets or branding copied |
| Reference | https://www.tradingview.com/chart/ | Interaction patterns only (toolbar, left drawing rail, right watchlist/object tree, time/price scales, shortcuts) |
| Script sandbox | QuickJS WASM (TS/JS/Pine subset) and Pyodide WASM (Python) inside a Web Worker hosted by a `sandbox: true` renderer with `contextIsolation: true`, `nodeIntegration: false`, `webSecurity: true` | WASM capability runtime with no host fs/network functions exposed; never rely on `utilityProcess.fork` for sandboxing (Node APIs remain available there) |

## 3. Charting library evaluation

Official docs and npm registry checked on 2027-01-01.

| Library | Licence | 100k-bar evidence | Fit | Verdict |
|---|---|---|---|---|
| TradingView Lightweight Charts 5.4.0 | Apache-2.0, **mandatory TradingView attribution notice + link** | v5.1 opt-in `enableConflation`; no official 100k/60fps benchmark | Series only; no Heikin Ashi, built-in volume pane or drawing tools; all custom primitives | Rejected: attribution branding requirement conflicts with independent O-Chart identity, and no drawings/built-ins |
| KLineChart 10.1.2 | Apache-2.0, no on-chart credit, but its `NOTICE` carries the TradingView Lightweight Charts attribution required by Apache-2.0 §4(d) | ~50 kB gzip, Canvas2D, no published 100k/60fps benchmark | 27 indicators, 16 drawings | Rejected: limited perf evidence and fixed indicator/drawing APIs do not fit our plugin + sandbox runtime |
| TradeCanvas 3.19.0 | MIT, no attribution | Vendor benchmark: flat 500–100k bars, ~0.32 ms/frame visible 100k (independent verification not performed) | Full terminal widget, 138 indicators, 76 drawings | Rejected: monolithic third-party widget, high coupling, its script worker is not our single sandboxed plugin contract, and vendor-supplied benchmarks are unverified |
| **Own Canvas2D renderer** | Own code (AGPL-3.0-only) | **Design:** visible-range culling (~300 bars/frame), typed-array per-pixel min/max envelope when >1 bar/pixel, static history canvas + overlay canvas for crosshair/drawings, off-UI-thread aggregation | Full control of candles, OHLC bars, line, area, Heikin Ashi, volume lane, drawings, scales and plugin outputs | **Chosen:** simplest architecture satisfying 60fps/100k bars, independent branding, and clean module boundaries. Perf verified by measurement, not assumption |

## 4. Architecture and module boundaries

```text
app/
  electron-builder.yml       Windows NSIS, macOS dmg, Linux AppImage + deb
  tsconfig.json              strict: true, noUncheckedIndexedAccess, exactOptionalPropertyTypes
  src/
    main/                    Node/Electron main: window, security, IPC, network proxy, atomic storage
    shared/                  Pure types and interfaces (no Node/DOM imports)
    data/                    Aggregation, SeriesStore, gap recovery, venue adapters, import, live feed
    chart/                   Canvas2D renderer, viewport, scales, series types, crosshair, drawings
    indicators/              Built-ins, plugin registry, worker runtime, Pine transpiler, sandbox
    ui/                      Dark-only shell, layouts, splitters, watchlist, dialogs, shortcuts, SVG icons
    renderer/                Renderer process entry (sandboxed) wiring UI + chart + data + IPC
  tests/                     Unit, property, golden and Playwright running-app tests
  fixtures/                  Deterministic synthetic provider-shaped payloads
```

Dependency direction: `renderer/ui` -> `chart` and `shared`; `renderer` -> `data`, `indicators`; `data` and `indicators` -> `shared`; `main` -> `shared`. No UI imports in data/indicators, no Node API imports in renderer-side modules, no network calls from the renderer (IPC to main).

### Shared contracts (`src/shared/contracts.ts`)

- `Bar` / `Trade` / `Timeframe` / `SeriesStore` — UTC ms, finite OHLCV, `closed` vs `forming`, ascending unique times.
- `DataAdapter` — `id`, `capabilities`, `fetchHistory(symbol, tf, limit)`, `subscribeTrades(symbol)`, `subscribeBars(symbol, tf)`, `discoverSymbols()`.
- `IndicatorPlugin` — `id`, `inputs`, `styles`, `compute(bars, params): Plot[]`, `computeIncremental(prev, newBars, params): Plot[]`; one interface for built-ins, TS/JS scripts, Pine subset and Python scripts.
- `ScriptRuntime` — `compile(source, language)`, `execute(bars, params)`, `dispose()`; returns typed `Plot[]` or structured `ScriptError` with line/message. Sandbox exposes no fs/network/host globals and enforces CPU/memory/time limits.
- `WorkspaceStore` — versioned document, append-only journal, atomic snapshot (temp + fsync + rename), quarantine corrupt records, migration hook.
- `OChartBridge` — frozen `contextBridge` API exposed to the renderer for IPC only.

## 5. Milestones and issues

All tasks live in GitHub milestone `Electron-TS-Rewrite`, one branch and PR per issue, independent review, CI green before merge.

| # | Milestone / issue | Exit evidence |
|---|---|---|
| M0 | #149 audit + backup + this plan | `legacy-rust` tag & `backup/legacy-rust` branch pushed; issues created |
| M0 | #150 scaffold + remove Rust; #160 main security; #162 docs & licences | lint, typecheck, Vitest, Electron build green in CI; security assertions |
| M1 | #151 core chart; #152 timeframes/aggregation | 6 chart types, pan/zoom/crosshair/scales, 100k-bar benchmark, aggregation tests |
| M2 | #153 data adapters; #154 workspace; #155 drawings; #156 indicators | DEMO + 7 venues, layouts/watchlist/search, drawings, built-ins + plugin |
| M3 | #157 TS/JS sandbox; #158 Pine v5 subset; #159 Python | sandbox escape tests, documented language subsets, running-app plots |
| M4 | #161 cross-platform installers; #163 running-app QA; #164 release | 3-OS CI artifacts, Playwright QA report with screenshots, GitHub release |

## 6. Performance targets

- 60 fps pan/zoom with 100,000 bars: p95 frame <= 16.7 ms on the reference machine, measured in the running app.
- Live tick updates coalesce to one commit/frame; UI thread never blocks on fetch, parsing, aggregation or script execution (Web Worker / main process).
- Visible-range rendering and cached static history layer; bounded queues and cancellation for superseded work.

## 7. Governance and sandbox authorization

The owner's rebuild directive explicitly authorizes replacing the Rust/D3D11/native-Windows-only decisions (D4/D7/D8) with Electron + strict TypeScript and sandboxed user scripts, superseding the legacy v1 no-scripting rule. See [ADR 0005](adr/0005-script-sandbox.md) for the sandbox design and its limits. Local governance docs (`AGENTS.md`, `index.md`, `plan.md`, `overview.md`) are updated in issues #150 and #162 to match this plan.

## 8. Risks and mitigations

| Risk | Mitigation |
|---|---|
| WASM sandbox is a capability boundary, not a hardened OS boundary | Run script workers inside a `sandbox: true` renderer, expose no fs/network host functions, enforce instruction/time/memory limits, and state the boundary honestly in docs |
| Pine Script is TradingView IP | Original transpiler implementing a documented subset only; no copied TradingView source, Pine stdlib implementation or branding; explicit errors for unsupported constructs |
| macOS dmg and Linux AppImage cannot be built on Windows | GitHub Actions matrix: `windows-latest` (NSIS), `macos-latest` (dmg), `ubuntu-latest` (AppImage + deb); attach all artifacts to the release |
| Live venue API changes or rate limits | Synthetic provider-shaped fixtures in CI; opt-in live smoke outside the gate; explicit feed states and capped-backoff reconnect |
| Licence incompatibility | AGPL-3.0-only app with MIT/Apache-2.0/MPL-2.0 dependencies, separate notices; Pyodide is MPL-2.0 file-level copyleft and stays an unmodified separate package with its own notices; no GPL-only or unknown-licence runtime deps |
| Legacy unmerged branches | Local branches `fix/144-same-ms-trade-dedupe` (also on `origin`, commit `c92c852`) and `test/145-accuracy-zero-volume-carries` remain unmerged although issues #144/#145 were closed externally; they are left untouched and are not deleted or merged without explicit owner instruction |