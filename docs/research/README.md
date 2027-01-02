# O-Chart research notes (issue #237)

Qualitative and quantitative evidence for the 2027-01 fix/redesign/release run. Everything here is either a measured fact from this repository/host or a cited public source; estimates and unmeasured items are labelled.

- **Measured on:** 2027-01-02, dev build of this worktree (branch `docs/237-research` from `main` @ `ad44ef5c`, v0.3.1), `npm ci && npm run build`, launched as `electron .`.
- **Hardware:** AMD Ryzen 5 2600 (6 cores / 12 threads), 11.93 GiB RAM, Windows 10 Pro 22H2 (10.0.19045, x64), Radeon RX 570 + Parsec/Virtual Display adapters, Node v26.4.0, Electron 45.8.3. The host display is 1920x1080 (Windows scaling appears to be 125%; see `ui-scaling.md`).
- **Isolation:** every running-app probe used a fresh `--user-data-dir` under the temp folder. The real `%APPDATA%\O-Chart` workspace was never opened.

## Notes

| File | Contents |
|---|---|
| [qualitative-ux.md](qualitative-ux.md) | How TradingView, Fidelity Active Trader Pro, thinkorswim and Webull handle drawing modes, snapping, keyboard, properties, indicator pickers, multi-chart layouts, watchlists/alerts, countdown and bar load; what users complain about; O-Chart's planned choices checked against the evidence. 73 cited sources, all accessed 2027-01-02. |
| [performance.md](performance.md) | Commands and raw numbers: CPU draw-call harness (10k bars + 5 studies + 50 drawings), cold/warm start (3 runs each), symbol switches, per-venue REST history fetch, CSV import, and live frame pacing at 10k and 100k bars with and without `--disable-gpu`. Includes before/after table templates. |
| [clicks.md](clicks.md) | Baseline click/keyboard/drag counts for common tasks with exact steps, plus before/after table for re-measurement after #231/#233/#234 land. |
| [ui-scaling.md](ui-scaling.md) | Top bar / drawing rail fit at 1280x720, 1366x768, 1920x1080 and at DPR 1 / 1.25 / 1.5 (Electron `--force-device-scale-factor` and CDP emulation), canvas backing-store scaling, below-fold controls. |

## Headline baseline numbers (v0.3.1, 2027-01-02)

| Item | Measured | Context |
|---|---|---|
| Draw-call submission, 10k bars + 5 studies + 50 drawings, pan/zoom | p50 1.19 ms, p95 1.62 ms, p99 8.67 ms, max 11.89 ms | `node bench/latency/targets.mjs`; `MockDrawContext` CPU submission only, not Canvas2D raster or compositor. |
| Cold start, BTCUSDT 1m Binance: history shown / live feed | 957–1021 ms / 1209–1294 ms | 3 fresh profiles, from `electron.launch` to status OHLC / `FEED · LIVE`. |
| Warm start (cache `cache/binance/btcusdt/1m.json`, 51,749 B) | history 550–615 ms, live 825–864 ms | 3 relaunches of the same profiles. |
| Symbol switch (click → new symbol price shown) | cached 17–19 ms; uncached ETHUSDT 87 ms, SOLUSDT 357 ms | One sample each, network dependent; live feed LIVE again 269–664 ms after click. |
| CSV import in the running app | 10k rows: 136 ms; 100k rows: 452 ms | `Imported 10000/100000 bars, quarantined 0`; DEMO pane, 1 pane. |
| Frame pacing, running app, 10k bars, pan (3 s) | `--disable-gpu`: 57.5 fps, rAF p95 16.8 ms, p99 33.3 ms, main thread busy 35.6%; GPU launch: 59.7 fps, p99 16.8 ms, busy 28.8% | 1 pane, 1280x720, DEMO-BTC pane; rAF cadence + CDP Performance metrics. |
| Frame pacing, 10k bars + SMA + RSI, pan | `--disable-gpu`: 57.4 fps, p99 33.3 ms, busy 32.7%; GPU: 58.4 fps, p99 20.5 ms, max 66.8 ms, busy 41.1% | Same probe. |
| Frame pacing, 100k bars + SMA + RSI, pan | `--disable-gpu`: 52.7 fps, p95 33.3 ms, busy 35.2%; GPU: 63.8 fps, p95 16.9 ms, busy 15.5% | Same probe; rAF p50 stays 16.7 ms (60 Hz). |
| Clicks: switch symbol + timeframe | 5 clicks + typing (4 if search auto-focuses); keyboard Ctrl+K → type → Enter = 0 clicks | Baseline UI, 1280x720. |
| Clicks: add indicator + set period / edit period later | 4 clicks + typing / 5 clicks + typing | Flat 9-item picker, no categories/favourites. |
| Clicks: draw trendline + change colour | 5 clicks + 1 drag (+ OS colour picker interaction) | Right-click → Properties… path; see `clicks.md`. |
| Clicks: 4-chart layout / right-panel toggle | 2 clicks / 1 click | Layouts → `4 charts · grid`; `Alt+1` alternative. |
| 1280x720 fit | top bar: 11 buttons fit; rail: 31 buttons need 708 px in 639 px → 3 controls below fold | Scrollable rail at 1280x720; 1 below fold at 1366x768; none at 1920x1080. |

## Measured vs. not measured

**Measured (facts from this host):** CPU draw-call submission; in-process DataEngine cache timing; running-app cold/warm start, symbol switch and CSV import timings; rAF frame pacing and main-thread task time during pan/zoom/hover at 10k and 100k bars in the running app; direct REST history latency for 7 venues × 4 timeframes; click/step counts; toolbar/rail fit and canvas backing-store scaling at DPR 1, 1.25 and 1.5.

**Not measured / limits:**
- **Hardware compositor presentation (vsync, PresentFrame)** — rAF cadence and CDP main-thread task time are the end of the measurement; GPU-synced frame-time budget and monitor scan-out are excluded. The GPU-enabled rows launch without `--disable-gpu` but still measure rAF, not presented frames.
- **Exchange event → screen latency** — still unavailable (`exchangeToScreen.available === false`) because bar time is bucket-open time, not exchange event time (see `docs/latency.md`).
- **Network variance** — cold/warm start has 3 runs each; symbol switches are one sample each; REST matrix is one sample per cell. Values depend on the public venues and this network path on 2027-01-02.
- **Other venues in the running app** — only Binance BTCUSDT/ETHUSDT/SOLUSDT 1m were switched in the UI; other venues/timeframes were measured at the adapter REST level only.
- **4-chart layout frame pacing** — not measured (multi-pane live updates are broken, #245); only time to render 4 pane elements was recorded (1606 ms).
- **100k bars in the app** — measured with 2 studies (SMA, RSI) and no drawings; the 5-study + 50-drawing case exists only in the CPU harness (`targets.mjs`).
- **Packaged exe** — all running-app numbers come from the built dev tree launched with `electron .`; `release/win-unpacked/O-Chart.exe` was not rebuilt for this research branch.
- **Memory / long sessions** — not measured.
- **Real multi-monitor mixed DPI** — not measured; DPI was exercised with Electron flags and CDP emulation only (`ui-scaling.md`).
- **Baseline defects present during measurement** — rendering accuracy bug #230, multi-pane live feed #245, drawing workflow #231 and rail overflow #233 were present in v0.3.1; baseline numbers include their effects.

## Re-measuring after fixes land

The probe scripts are local, untracked helpers under `docs/research/probes/` in this worktree (not committed — only the markdown files are; ESLint ignores `docs/**`, and the probes are excluded from `git add` by never staging them). Raw outputs stay in `bench/out/` (untracked). Run from the worktree after `npm ci && npm run build`:

```powershell
node bench/latency/targets.mjs            # CPU draw-call submission + in-process DataEngine
node docs/research/probes/perf-probe.mjs             # cold/warm start x3 (live Binance BTCUSDT 1m) + first frame-pacing pass
node docs/research/probes/probe3-final.mjs           # symbol switches, CSV import, frame pacing (--disable-gpu)
node docs/research/probes/probe3-final.mjs --gpu     # same without --disable-gpu (Radeon RX 570 host)
node docs/research/probes/rest-probe.mjs             # direct REST history, 7 venues x 4 timeframes
node docs/research/probes/clicks-probe.mjs           # baseline click counts, picker/layout/alert flows
node docs/research/probes/draw-probe.mjs             # drawing selection/properties/undo behaviours
node docs/research/probes/dpi-probe.mjs              # 1280x720 geometry + CDP DPR emulation
node docs/research/probes/dpi-force-probe.mjs        # real Electron --force-device-scale-factor 1 / 1.25 / 1.5
```

Raw JSON outputs and screenshots stay in `bench/out/` (untracked, not part of the PR): `research-clicks.json`, `research-draw.json`, `research-perf-default.json`, `research-probe3-nogpu.json`, `research-probe3-gpu.json`, `research-rest.json`, `research-scaling.json`, `research-force-dpr.json`, `research-import-live-mix.json` and the `research-*.png` screenshots.

Each note has a **Before / After** table with an empty `After` column so post-fix runs can be filled in without restructuring the documents.

## Findings filed during research

- **#248 (P1)** — CSV import on a live pane keeps appending venue live bars into the imported series (mixed prices, watchlist +46000%, crushed chart). Probe: `docs/research/probes/import-live-probe.mjs`.
- Already tracked, linked with baseline evidence in comments: #229 (Deribit/Hyperliquid history errors, OKX 300 / Coinbase 350 caps), #231 (drawing workflow), #233 (rail overflow, click cost), #234 (flat 9-item picker), #235 (REST/start/switch baseline).
