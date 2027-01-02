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

## 5. UI redesign v0.4 run (2027-01-02, issue #233)

All numbers below are real outputs from the running Electron build on this machine (Windows 10 Pro 22H2, default display scaling 125%, 1280x720..2560x1440) with isolated temporary `--user-data-dir` profiles.

### Before / after geometry (1280x720)

| Measurement | Before (main @ ad44ef5c, 0.3.1) | After (#233) |
|---|---|---|
| Drawing rail content width | 42 px, 31 flat buttons | 58 px, cursor + 4 flyout groups (23 tools) + 9 actions |
| Rail clientHeight / scrollHeight at 1280x720 | 639 / 708 (scrollbar) | 648 / 648 (no scrollbar) |
| Rail with 4 pinned favourites | n/a | 648 / 648 |
| Rail with bottom panel open (+4 pins) | n/a | 468 / 468 (container-query compact rows; 696/696 and 516/516 at 1366x768) |
| Top bar client/scroll | fits | 1280 / 1280, clientH 45 / scrollH 45, all buttons inside bar |
| Document horizontal overflow | none | none at 1280, 1366, 1920, 2560 |
| Candle countdown in DOM | absent | `.ochart-pane-countdown` 00:27..00:06 ticking + status `CLOSE mm:ss`; `—` for ticks/ranges/replay/imported |
| Settings / drawing properties dialog | 440 px single-column rows | 560 px sectioned; settings 560x558 (body 509/509), properties 560x634 (body 585 client / 589 scroll) |
| Alerts dialog body | 340 px nested card, clipped Webhook placeholders | 560 px dialog, body 558/558, Webhook URL + secret inputs 526 px (client 525 = scroll 525) |
| Replay dialog | 340 px card, status 0 / N, chart blank | 560 px panel, status `499 / 499 bars · 100%`, OHLC populated, chart visible, countdown `—` |
| Objects row label at 268 px | "Trei" clipped | "Trend line" label scrollWidth <= clientWidth, 7 actions inside panel |

### DPI matrix (running app, `tests/e2e/ui-redesign.spec.ts`, real log excerpt)

Launch args `--force-device-scale-factor=<scale> . --disable-gpu --user-data-dir=<temp>` (switch before the app path); window content size set through `BrowserWindow.setContentSize`; `window.devicePixelRatio` reported by Chromium. 1366 px at 125% reports innerWidth 1368 due to Windows physical-pixel rounding.

| Requested size | DPR 1 rail / doc / canvas backing | DPR 1.25 rail / doc / canvas backing | DPR 1.5 rail / doc / canvas backing |
|---|---|---|---|
| 1280x720 | 648/648, 1280=1280, 954 px (ratio 1.000) | 648/648, 1280=1280, 1193 px (ratio 1.2505) | 648/648, 1280=1280, 1431 px (ratio 1.500) |
| 1366x768 | 696/696, 1366=1366, 1040 px (1.000) | 696/696, inner 1368=1368, 1303 px (1.2505) | 696/696, 1366=1366, 1560 px (1.500) |
| 1920x1080 | 1008/1008, 1920=1920, 1594 px (1.000) | 1008/1008, 1920=1920, 1993 px (1.2503) | 1008/1008, 1920=1920, 2391 px (1.500) |
| 2560x1440 | 1368/1368, 2560=2560, 2234 px (1.000) | 1368/1368, 2560=2560, 2793 px (1.2502) | 1368/1368, 2560=2560, 3351 px (1.500) |

DPR 1 also verified right-panel hidden (canvas widens 954 -> 1222 px, rail 648/648) and bottom panel open (canvas 954x438, rail 468/468 with 4 pins); DPR 1.25 and 1.5 verified the same toggles at 1280x720. Raw row sample from the Playwright log:
`{"label":"1280x720@1.5","dpr":1.5,"inner":[1280,720],"rail":{"clientH":648,"scrollH":648,"clientW":57,"scrollW":57},"topbar":{"clientH":45,"scrollH":45,"clientW":1280,"scrollW":1280},"doc":[1280,1280],"backing":{"width":1431,"height":972,"cssWidth":954}}`.

### Isolated-userData E2E (`npx playwright test tests/e2e/ui-redesign.spec.ts --reporter=list`)

10 tests, all green: rail/top bar fit at 1280x720, 1366x768, 1920x1080, 2560x1440; grouped flyouts expose all 24 tools, close on Escape/outside click, focus returns to trigger, most-used tool promoted after reload; pinned favourites persist across reload, cap at 4, compact rail stays scroll-free; 1m countdown ticks down (sampled 00:xx -> 2.3 s later), 5s resets each bar and stays <= 5 s, 1T shows `—` immediately and 1m resumes; personalisation (colours #123456/#00ff88, stay mode, pin, Line chart style, volume off, bottom panel open) survives reload and Reset restores appearance + workspace defaults; alert/import-export/replay dialogs have no clipped controls; Objects panel shows full labels + 7 actions at 268 px; interval box accepts 10R and rejects invalid text with a range-bars hint; CSV import (100 bars, close 100..199) while the mock bridge emits live klines shows `FEED · IMPORTED (snapshot)`, OHLC `O 198.5000  H 200.0000  L 198.0000  C 199.0000`, watchlist `199.0000` / `+0.51%` unchanged after emitting 777.77, then clicking the IMPORTED chip reloads live history and a later 888.88 kline updates OHLC and restarts the countdown; DPR 1/1.25/1.5 matrix above.

Rebased on main after #253 (isolated E2E launch helper: `tests/e2e/launch.ts`), #234 and #255, the **full suite** `npm run test:e2e` ran locally against isolated temp userData: **40 passed (3.9 min)** — indicators-234 (3), latency-store (1), latency (3; p95 81.83 / 84.46 / 82.79 ms for 1s / 1m / 5m), parity-integration (15, including the #239 replay expectations updated to open at the latest closed bar and the compact `L`/`H` object flags), qa (6, including the always-visible "O-Chart" wordmark at narrow widths), shell-integration (2), ui-redesign (10), workspace-isolation (3). `npm run check` after the same rebase: 65 test files / 591 tests passed, licences 359 packages 0 outside allowlist, advisories 0, secret scan 0 hits, build `dist/renderer/bundle.js 798.5kb`.

Narrow-window check (run probe, no screenshots in repo): at 1024x768, 1100x720 and 900x600 the brand shows "O-Chart", `document.body.innerText.includes('O-Chart')` is true, `topbar.scrollWidth === clientWidth`, no top-bar button is clipped, and the rail fits (696/696, 648/648, 528/528).

### Screenshots (`docs/evidence/ui/`)

- Before (main 0.3.1 @ 1280x720): `before-1280x720-live.png` (31-button scrolling rail, no countdown), `before-1280x720-drawn.png` (Objects row "Trei" clip), `before-1280x720-alerts.png` (narrow nested card, clipped webhook fields), `before-1280x720-replay.png` (blank chart, 0 / N).
- After (this branch @ 1280x720 unless noted): `after-1280x720.png`, `after-1366x768.png`, `after-1920x1080.png`, `after-1280x720-flyout.png` (trend flyout with shortcuts + pin stars), `after-1280x720-pinned.png` (4 pins + stay mode), `after-1280x720-objects.png` (full "Trend line" labels, action strip), `after-1280x720-drawing-properties.png`, `after-1280x720-settings.png`, `after-1280x720-alerts.png`, `after-1280x720-import-export.png`, `after-1280x720-replay.png` (499/499 bars · 100%, chart visible), `after-1280x720-bottom-panel.png`, `after-1280x720-dpr150.png` (DPR 1.5).

### Not verified / limits

- Windows display scaling was exercised through Chromium's `--force-device-scale-factor` (DPR 1, 1.25, 1.5) rather than the OS Settings slider / mixed-DPI multi-monitor setups; the machine's native 125% scaling was the default during probes.
- The packaged installer/portable exe was not rebuilt or E2E-tested in this branch (CI `build-win` does that after merge).
- Visual pixel-diff snapshots are not automated; screenshots above are the reviewed evidence.
