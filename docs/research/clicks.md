# Clicks and steps for common tasks — baseline and after

Issue #237. **Baseline:** v0.3.1, worktree `237-research` from `main` @ `ad44ef5c`, `npm ci && npm run build`, launched as `electron .`, 2027-01-02.
**Environment:** AMD Ryzen 5 2600, 11.93 GiB RAM, Windows 10 Pro 22H2 x64; built dev tree; fresh isolated `--user-data-dir` per probe; viewport **1280x720** via Playwright `setViewportSize`; `--disable-gpu`; default pane `BTCUSDT · 1m · BINANCE` live (`FEED · LIVE`), waited for before counting.
**Probes (local, untracked):** `docs/research/probes/clicks-probe.mjs` → `research-clicks.json`; `docs/research/probes/draw-probe.mjs` → `research-draw.json`.

## Counting rules

- **Click** = one pointer press + release on a control, menu item, row or text field (clicking a text field to focus it counts as 1 click). Right-click counts as 1 click.
- **Typing** (Playwright `fill`) and **drags** (mouse down → move → up on the canvas) are listed separately and are not counted as clicks.
- Steps were executed with Playwright locators from the baseline UI and each outcome was verified (saved workspace document via `window.ochart.loadWorkspace()` after `Ctrl+S`, or visible DOM state).
- The OS colour picker opened by `<input type="color">` cannot be automated; the colour value was set programmatically. A real user also clicks the colour swatch (**+1 click**) and interacts with the OS dialog (not counted).

## Baseline click counts (v0.3.1)

| # | Task | Clicks | Typing / drags | Exact baseline steps | After | Notes |
|---|---|---|---|---|---|---|
| A | Switch symbol + timeframe: BTCUSDT 1m → ETHUSDT 5m | **5** (4 if the search field auto-focuses; the probe clicked the field explicitly) | type "ETH" (1 fill) | click `Change symbol (Ctrl+K)` → click symbol search field → type `ETH` → click `ETHUSDT` result → click `Change interval` → click `5m` | TBD | Interval menu opened with 25 buttons (24 presets + `Apply custom interval`). Keyboard path measured separately: `Ctrl+K` → type `BTCUSDT` → `Enter` selected the symbol with **0 clicks and 2 key presses** (+ typing). |
| B1 | Add indicator with a custom period: SMA, Length 9 | **4** | type "9" (1 fill) | click `Indicators and scripts (/)` → click `Simple Moving Average` row → click `Length` field → type `9` → click `Add selected indicator to the active chart` | TBD | Saved study: `pluginId: sma, inputs.period: 9`. Picker at baseline: 3 tabs (Indicators / Active / Script editor), filter field, **flat 9-row list** (sma, ema, vwap, bollinger, rsi, macd, atr, stochastic, volume), **no category controls, no favourites**. |
| B2 | Edit that indicator's period later: 9 → 21 | **5** | type "21" (1 fill) | click `Indicators and scripts (/)` → click `Active` tab → click `Edit indicator settings` gear → click `Length` field → type `21` → click `Save indicator settings` | TBD | Dialog title `Simple Moving Average settings`; saved period 21. (Add-default-without-edit would be 3 clicks: button, row, Add — derived from B1, not separately run.) |
| C | Draw trendline and change its colour | **5** + OS colour dialog (4 automated: rail, right-click, Properties…, Apply, plus 1 colour-swatch click not automated) | 1 drag | click `Trend line (Alt+T)` rail button → drag on canvas → right-click the drawn line (1) → click `Properties…` (1) → click colour swatch (1, opens OS picker) → click `Apply drawing style` (1) | TBD | Measured with `draw-probe.mjs`: context menu on the line had `Properties…, Duplicate, Lock, Hide, Delete`; dialog showed `Object: trendline`; colour `#ff00aa` persisted in the workspace drawing style. **Alternative path:** right panel `Objects` tab (1) → row `Drawing properties` gear (1) → colour swatch (1) → Apply (1) = 4 clicks after drawing. |
| D | Switch to a 4-chart layout | **2** | — | click `Layouts` → click `4 charts · grid` | TBD | 4 panes created (`BTCUSDT · 1m` × 4) within 1606 ms; layout menu: Single chart, 2 charts · vertical, 2 charts · horizontal, 4 charts · grid, Open layout Default, Save a copy of this layout. Only the last pane receives live updates in baseline (#245) — not counted here. |
| E | Toggle right panel | **1** per toggle (hide = 1, show = 1) | — | click `Toggle right panel (Alt+1)` | TBD | Hides/shows `.ochart-right-panel` (268 px wide). `Alt+1` is the keyboard equivalent shown in the button title (E2E-verified on main). |
| F | Turn chart grid off (Chart settings) | **3** | — | click `Chart settings` → click `Show chart grid` checkbox → click `Apply settings` | TBD | CSS `--grid-visible` went 1 → 0. |
| G | Add a bar-close alert | **5** | type rule id + price level (2 fills) | click `More tools` → click `Alerts` → click `Rule id` field → type → click `Price level` field → type → click `Add alert` | TBD | Dialog title `Alerts (bar close only)`. |

Derived comparison: a user who wants the four most common chart actions (symbol + timeframe, indicator, layout, right panel) spends **5 + 4 + 2 + 1 = 12 clicks** in the baseline UI (or 11 if the symbol search field auto-focuses, not counting typing, drags and the colour swatch). After #233/#234/#231 land, re-measure the same rows.

## Baseline behaviours observed while counting (evidence for open issues)

These were observed in the same probes and are **not new bugs** — they are inputs for the owners of #231/#233/#234:

| Observation | Probe evidence | Owner issue |
|---|---|---|
| After clicking `Trend line` and dragging once, `aria-pressed` stays on `Trend line (Alt+T)`; a second drag without re-selecting the tool creates a **second** drawing (drawings 1 → 2). **Esc** returns the rail to `Cursor (Alt+Q)`. | `draw-probe` / `clicks-probe` | #231 |
| After drawing, the rail `Drawing properties` button opens the dialog with `Object: drawing` (no drawing target): Apply only changes default style, the saved drawing style stays `#2962ff`. Right-click on the line → `Properties…` correctly shows `Object: trendline` and applies. | `clicks-probe`, `draw-probe` | #231 |
| Right panel `Objects` tab: clicking the drawing row marks it `.is-selected`; the rail `Drawing properties` button then shows `Object: trendline`. | `draw-probe` | #231 |
| With `Trend line` active, left-clicking an existing line and pressing `Delete` increased drawings 2 → 3 instead of deleting (the click started a new drawing instead of selecting). | `draw-probe` | #231 |
| `Ctrl+Z` after a second drag reverted drawings 2 → 1 in the saved workspace. | `draw-probe` | #231 (undo works for add) |
| Drawing rail at 1280x720: 31 buttons need 708 px but only 639 px are available → `Redo (Ctrl+Y)`, `Drawing properties` and `Delete selected drawing (Delete)` sit below the fold behind a scrollbar. | `clicks-probe` geometry | #233 |
| Indicator picker: 9 flat rows, no categories, no favourites. | `clicks-probe` | #234 |
| 4-chart layout: 4 panes created before data load; multi-pane live updates are broken (#245). | `clicks-probe` | #245 |
| Import on a live pane keeps appending venue live bars into the imported series. | `import-live-probe` | #248 (filed) |

## Other keyboard shortcuts visible in the baseline UI (not all exercised here)

From button/tool titles and existing E2E on `main`: `Ctrl+K` symbol search (exercised: type + Enter selects), `Ctrl+S` save layout (exercised as verification in probes), `Ctrl+Z` / `Ctrl+Y` undo/redo (exercised), `Esc` closes dialogs / returns drawing rail to Cursor (exercised), `Alt+1` right panel, `Alt+2` bottom panel, `Alt+T` trend line, `Alt+Q` cursor, `Alt+L` / `Alt+S` long/short position, `Ctrl+Alt+M` magnet, `Ctrl+Alt+L` lock all, `Ctrl+Alt+H` hide all, `Delete` delete selected drawing, `/` indicators (all shown in titles; only those marked "exercised" were driven in these probes).

## After / re-measurement

| Task | Baseline clicks (2027-01-02) | After (#231/#233/#234) | Target direction |
|---|---|---|---|
| A Switch symbol + timeframe | 5 (4 auto-focus) + typing; 0 clicks keyboard | TBD | No worse than baseline; keep keyboard path ≤ 2 keys + typing |
| B1 Add indicator with custom period | 4 + typing | TBD | Search/favourites path ≤ 3 clicks once favourited (proposal) |
| B2 Edit indicator period later | 5 + typing | TBD | No worse than baseline |
| C Draw trendline + change colour | 5 + 1 drag (+ OS colour dialog) | TBD | Fewer clicks if quick style bar/floating properties are added; critical: properties must target the selected drawing |
| D 4-chart layout | 2 | TBD | ≤ 2 |
| E Right panel toggle | 1 | TBD | 1 (plus keyboard) |
| F Chart grid toggle | 3 | TBD | ≤ 3 |
| G Add bar-close alert | 5 + 2 typing | TBD | ≤ 5 |

Re-run `node docs/research/probes/clicks-probe.mjs` and `node docs/research/probes/draw-probe.mjs` in the updated worktree after `npm run build` and replace this table. Selectors in the probe scripts use button `title` attributes; if #233 renames titles, update the locators (the probe fails loudly if a step is missing).
