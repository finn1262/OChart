# OChart ↔ TradingView charting parity checklist

This is the binding contract for the 2026-12-31 charting parity run. Every item has an observable pass criterion. Do not rely on memory of how TradingView "probably" works: recheck the live site when a behaviour is unclear and update this checklist.

**Evidence tags** (recorded 2026-12-31):
- `[LIVE]` — directly observed/interacted with `https://www.tradingview.com/chart/` in a real browser (in-app Chromium, 467x686 and 1200x800).
- `[HELP]` — TradingView Help Center (`tradingview.com/support/...`) or Charting Library / Lightweight Charts documentation (`tradingview.com/charting-library-docs/...`, `tradingview.github.io/lightweight-charts/docs/...`).
- `[LIVE+HELP]` — both.

**Verification method:** run OChart next to TradingView in the real browser and exercise each item with real mouse/keyboard input; passing automated tests alone does not close an item. OChart is a native Windows Direct3D 11 application (owner directive D7, `AGENTS.md`), so "in a browser" means TradingView open in the browser beside the running native OChart window; OChart itself does not run in a browser. Record per-item evidence in `docs/testing.md` (tracked) and the workspace-local `.swarm/parity-run-qa.md` (untracked, outside the `app/` git root). Copy behaviour and layout conventions only — never TradingView code, icons, logo or branding, and never scrape its data.

**Status column:** `[ ]` unverified, `[x]` verified on the running app beside TradingView. Implementation in code does **not** set `[x]`; the running-app QA pass is tracked in issue #130. Statuses below reflect the final 2027-01-01 QA pass on `main` @ `ea5e3ca` (29 verified / 31 remaining, evidence in `.swarm/parity-run-qa-final.md`, `.swarm/parity-run-qa-p1p3.md`, `.swarm/parity-run-qa-p2.md` and `docs/testing.md` §3.10). Remaining `[ ]` items are either explicitly unavailable in v1, require the full 102-tool lifecycle matrix, or depend on manual/exchange checks outside this run; issue #130 stays open until they are resolved or owner-accepted.

### Implementation coverage on `main` @ `ea5e3ca` (2027-01-01, all implementation PRs merged)

| Area | Implemented | Still open |
|---|---|---|
| **P1 chart interaction** | Issue #124 / PR #133 implements most of P1-01..P1-12 in code: 1:1 pointer-captured panning, free `+` crosshair tag and bar-stepped vertical crosshair, weak/strong magnet with Ctrl toggle, wheel zoom (cursor time / Ctrl price / Shift pan), time- and price-axis drag stretch, `- / + / Reset` axis controls, double-click axis reset and auto-scale, price-scale modes/context menu (Regular/Percent/Indexed/Logarithmic/Invert), the implemented keyboard chart navigation subset (`Left/Right`, `Ctrl+Arrows`, `Alt+Shift+Arrows`, `Home/End`, `Alt+R`, `Alt+L`, `Alt+I`, `Alt+P`), and the cached crosshair-only display-list path (10k bars p95 0.300 ms in [benchmarks.md](benchmarks.md) section 5.5). Issue #140 adds visible `A`/`L` price-axis badges (P1-07/P1-09), plot double-click and `Alt+Enter` pane maximize/restore (P1-08), **Lock price to bar ratio** and **Move scale to left/right** in the price-scale menu (P1-10), `Alt+D` Object tree toggle and `<`/`>` time-axis scroll buttons (P1-11/P1-13), and P3-A Edit list disabled states. | Running-app QA beside TradingView (#130); explicit v1-unavailable shortcuts (`Alt+G`, `Alt+Click`, `Shift+F`, instant letter/number/Comma switching; see [shortcuts.md](shortcuts.md)); P1-04 weak-magnet crosshair UI selector. |
| **P3-A / P3-B / P3-C intervals** | #126/PR #132 (full `Timeframe` catalogue, DST-safe `SessionCalendar`, `RangeBarBuilder` from raw trades, honest capability declarations), #128/PR #138 (grouped interval dropdown, starred favourites, custom `<N>` entry, seconds/range live wiring), #129/PR #137 (exchange session rules and opt-in OHLCV accuracy harness), #140/PR #142 (Edit list disabled capability states). | Running-app QA (#130); unresolved Deribit `BTC-1JAN27` dated-future higher-timeframe price discrepancy; 1-hour real-endpoint soak and forming OHLCV value parity. |
| **P2 tools and lifecycle** | #125/PR #136 (102 tool variants across 19 categories, one shared `ToolSpec` base, OChart-native geometry generator, weak/strong magnet, forward-compatible storage params) and #127/PR #139 (19 category flyouts, OChart-native icons, Magnets/Keep/Lock/Hide/Remove flyouts, Object tree / Data window, shortcuts, Zoom-in rectangle, Measure, favourites toolbar), plus #140/PR #142 (per-symbol drawing stash on symbol-search switch). | Running-app running of the full 102-tool lifecycle matrix (#130); documented v1-unavailable options (Snap to indicators, icon picker groups, long-press values tooltip, nested groups, cross-layout sync, order hiding). |

---

## P1 — Chart interaction (Priority 1; blocks all drawing tools)

| ID | Source | Behaviour and observable pass criteria | Status |
|---|---|---|---|
| P1-01 | `[LIVE+HELP]` | **1:1 panning:** left-drag inside the plot moves the visible bars and price range by exactly the pointer delta (no jumps, no rubber-banding, no accumulated rounding drift). Panning continues when the pointer leaves the chart/window mid-drag (mouse capture), and stops cleanly on release. | [x] |
| P1-02 | `[LIVE]` | **Free horizontal crosshair:** the horizontal line and right price-axis tag follow the pointer's interpolated price freely (shown with `+` prefix when free). It does **not** snap to OHLC by default. | [x] |
| P1-03 | `[LIVE+HELP]` | **Bar-stepped vertical crosshair:** the vertical line and bottom time-axis tag step bar by bar (snap to the nearest bar slot centre, including extrapolated empty slots to the right of the last bar); header/status OHLC readout shows that bar (latest bar on empty slots). | [x] |
| P1-04 | `[HELP]` + OChart invariant | **Magnet/Ctrl price snap:** price snaps to the nearest OHLC only when magnet mode is on or Ctrl is temporarily held; releasing Ctrl immediately restores the free price at the same pointer position. Crosshair snapping respects weak/strong magnet sensitivity. | [ ] |
| P1-05 | `[LIVE+HELP]` | **Wheel zoom:** mouse wheel over the plot zooms the time scale around the cursor (10% per notch on OChart's existing scale; no jump of the bar under the cursor). `Ctrl + wheel` zooms the price axis around the cursor price and switches that price axis to manual (auto-scale off). `Shift + wheel` pans horizontally. | [x] |
| P1-06 | `[LIVE]` | **Time-axis drag:** dragging the bottom time-axis labels stretches/compresses the time scale (zoom in/out), never pans the candles horizontally; on drag, the time-axis `− / + / reset` controls appear. | [x] |
| P1-07 | `[LIVE]` | **Price-axis drag:** dragging the right price-axis labels stretches/compresses that pane's price scale and turns auto-scale off (`A` auto button becomes inactive); other panes' price scales are independent. | [x] |
| P1-08 | `[LIVE]` | **Double-click axis reset:** double-clicking the time axis resets the time scale (and view) to fit the data; double-clicking the price axis re-enables auto-scale (`A` active) and fits visible high/low. Double-clicking the plot maximizes/minimizes a pane (existing OChart behaviour stays intact). | [x] |
| P1-09 | `[LIVE+HELP]` | **Auto-scale:** price axis auto-fits visible bars plus visible overlay studies while auto-scale is on; dragging the price axis or Ctrl+wheel freezes it; clicking the `A` auto-scale button on the price axis, double-clicking the price axis, or choosing Auto in the price-axis context menu re-enables auto-fit. (`a` on the keyboard opens symbol search on TradingView, verified live 2026-12-31, so it is NOT the auto-scale key.) `Alt + R` / `Ctrl + 0` resets the whole chart view. | [x] |
| P1-10 | `[LIVE+HELP]` | **Price-scale context menu / modes:** right-click the price axis offers Auto (fits data to screen), Lock price to bar ratio, Invert scale (`Alt + I`), Regular / Percent (`Alt + P`) / Indexed to 100 / Logarithmic (`Alt + L`), Move scale to left, and Labels/Lines settings. At minimum Auto, Invert, Logarithmic and Regular work with visible axis-label change. | [x] |
| P1-11 | `[HELP]` | **Keyboard chart navigation:** `ArrowLeft`/`ArrowRight` move chart 1 bar; `Ctrl+ArrowLeft`/`Ctrl+ArrowRight` move further; `Ctrl+ArrowUp`/`Ctrl+ArrowDown` zoom in/out; `Alt+Shift+ArrowLeft`/`Right` jump to first/last bar; `Alt + R` resets view; `Alt + L` toggles log scale; `Alt + I` inverts scale; `Alt + G` Go to date, `Alt + D` Data window, `Alt + Enter` / `Alt + Click` maximize/minimize chart, `Ctrl + Double-click` collapse/expand pane, `Shift + F` fullscreen, any letter key changes symbol, any number key or Comma changes interval. (When a drawing is selected, arrows nudge the drawing by 1 bar / 1 min tick per `P2-30`.) | [ ] |
| P1-12 | OChart performance invariant | **Refresh-rate smoothness with 10,000 bars:** moving the crosshair does not rebuild/redraw candles (crosshair-only display-list path); pan/zoom and crosshair stay at display refresh rate with 10,000 bars loaded. Record p50/p95/p99 frame time before/after on the reference fixture. | [ ] |
| P1-13 | `[LIVE]` | **Chart management utilities (plot-adjacent):** Measure tool ruler and Zoom-in rectangular selection tool available from the left toolbar (`P2-12`, `P2-20`), plus the observed bottom time-axis scroll left/right buttons, date-range buttons and `− / + / reset` zoom controls. | [ ] |

---

## P2 — Drawing tools (Priority 2)

### P2-A — Tool catalogue (every category and individual tool in TradingView's left toolbar, `[LIVE+HELP]` 2026-12-31)

Open a category's tool flyout with the small `>` arrow on its left-toolbar icon (`[LIVE]`). Each tool must be **placeable**, **selectable**, **movable**, **reshapable**, **stylable**, **lockable**, **hideable**, **clonable**, **deletable**, **undoable/redoable**, and **anchored in time+price so it survives timeframe changes and symbol switches** (see `P2-B`, OChart persistence invariant). Implement geometry/rendering with OChart's own primitives; no TradingView icon/asset copying.

| ID | Category | Individual tools (all required) | Status |
|---|---|---|---|
| P2-01 | **Cursors** | Cross, Horizontal cursor, Vertical cursor, Dot, Arrow, Demonstration, Magic, Eraser (+ "Values tooltip on long press" option) | [ ] |
| P2-02 | **Trend tools — Lines** | Trendline, Ray, Info line, Extended line, Trend angle, Horizontal line, Horizontal ray, Vertical line, Crossline | [ ] |
| P2-03 | **Trend tools — Channels** | Parallel channel, Regression trend, Flat top/bottom, Disjoint channel | [ ] |
| P2-04 | **Trend tools — Pitchforks** | Pitchfork, Schiff pitchfork, Modified Schiff pitchfork, Inside pitchfork | [ ] |
| P2-05 | **Gann and Fibonacci — Fibonacci** | Fib retracement, Trend-based fib extension, Fib channel, Fib time zone, Fib speed resistance fan, Trend-based fib time, Fib circles, Fib spiral, Fib speed resistance arcs, Fib wedge, Pitchfan | [ ] |
| P2-06 | **Gann and Fibonacci — Gann** | Gann box, Gann square fixed, Gann square, Gann fan | [ ] |
| P2-07 | **Patterns — Chart patterns** | XABCD pattern, Cypher pattern, Head and shoulders, ABCD pattern, Triangle pattern, Three drives pattern | [ ] |
| P2-08 | **Patterns — Elliott waves** | Elliott impulse wave (1·2·3·4·5), Elliott correction wave (A·B·C), Elliott triangle wave (A·B·C·D·E), Elliott double combo wave (W·X·Y), Elliott triple combo wave (W·X·Y·X·Z) | [ ] |
| P2-09 | **Patterns — Cycles** | Cyclic lines, Time cycles, Sine line | [ ] |
| P2-10 | **Forecasting and measurement — Forecasting** | Long position, Short position, Position forecast, Bars pattern, Ghost feed, Sector | [ ] |
| P2-11 | **Forecasting and measurement — Volume-based** | Anchored VWAP, Fixed range volume profile, Anchored volume profile | [ ] |
| P2-12 | **Forecasting and measurement — Measurers** | Price range, Date range, Date and price range | [ ] |
| P2-13 | **Options strategies** | Long call, Short put, Long put, Short call | [ ] |
| P2-14 | **Geometric shapes — Brushes** | Brush, Highlighter | [ ] |
| P2-15 | **Geometric shapes — Arrows** | Arrow marker, Arrow, Arrow mark up, Arrow mark down | [ ] |
| P2-16 | **Geometric shapes — Shapes** | Rectangle, Rotated rectangle, Path, Circle, Ellipse, Polyline, Triangle, Arc, Curve, Double curve | [ ] |
| P2-17 | **Annotation tools — Text and notes** | Text, Note, Price note, Pin, Table, Callout, Comment, Price label, Signpost, Flag mark | [ ] |
| P2-18 | **Annotation tools — Content** | Image, Post, Idea (OChart local equivalents: image annotation and local note cards; no community posting, per v1 non-goals) | [ ] |
| P2-19 | **Icons** | Icon picker with emoji/symbol groups (OChart's own glyph set; click to place an icon anchored to time+price) | [ ] |
| P2-20 | **Chart management utilities** | Measure (ruler), Zoom in (drag rectangle), Magnets (Weak magnet / Strong magnet / Snap to indicators), Keep drawing, Lock drawings / Lock indicators / Lock all, Hide drawings / Hide indicators / Hide positions and orders / Hide all, Sync drawings options, Remove objects (drawings / indicators / both with counts, "Always remove locked drawings" option) | [x] |

### P2-B — Drawing lifecycle, persistence, shortcuts (all `[LIVE+HELP]` unless noted)

| ID | Behaviour and observable pass criteria | Status |
|---|---|---|
| P2-21 | **Full lifecycle for every tool in P2-01..P2-19:** place (click / multi-click / drag as appropriate), select by clicking body or handle, move whole drawing, reshape via handles, style (colour, line style, width, opacity/fill, font size/labels, text), lock, hide, clone, delete, undo (`Ctrl+Z`) and redo (`Ctrl+Y`). OChart design requirement: single shared base type/behaviour with per-tool geometry — no duplicated lifecycle code. | [ ] |
| P2-22 | OChart persistence invariant — **Per-symbol and timeframe-independent anchoring:** anchors stored in UTC ms + price (data space), never pixels; switching timeframe keeps the drawing at the same time/price and redraws its geometry at the new scale; switching symbol stashes and restores that symbol's drawings; workspace save/reload restores them. | [x] |
| P2-23 | **Magnet modes:** Off (free), Weak magnet (snaps only near OHLC within a distance threshold), Strong magnet (always snaps to nearest OHLC), optional Snap to indicators. Magnet applies to crosshair and to drawing creation/move/resize. Ctrl temporarily toggles the active magnet mode. | [ ] |
| P2-24 | **Keep drawing:** when armed, placing a drawing immediately readies another of the same tool; when off, cursor returns to Cross after placement. | [x] |
| P2-25 | **Lock all / Hide all / Remove objects:** global toggles and flyouts match P2-20; locked drawings cannot be moved/reshaped/deleted until unlocked (unless "Always remove locked drawings" is checked); hidden drawings stay persisted and reappear when unhidden. | [x] |
| P2-26 | **Object list (Object tree):** right-side panel (`[LIVE]`: tabs Object tree / Data window; header actions Create a group of drawings, Clone/Copy, Move to, Manage layout drawings) lists all drawings on the active symbol with name/type, visibility (eye), lock, select, delete, clone, nested group creation and multi-select; selecting an entry highlights the drawing on the chart and vice versa. | [ ] |
| P2-27 | **Constrain & Shift shortcuts:** `Shift` constrains trendline/channel to 45°/horizontal, Rectangle to Square, Ellipse to Circle, Gann box to fixed increments; `Shift + drag` on an existing drawing moves it strictly horizontally or vertically. | [ ] |
| P2-28 | **Measure with Shift+click:** holding Shift and clicking two points shows the temporary Measure readout (price change, %, bars, time) without activating the ruler tool; normal click removes the measurement. | [x] |
| P2-29 | **Multi-select & clone:** `Ctrl + click` toggles drawings in/out of selection; `Ctrl + drag` clones the selected drawing(s); `Ctrl + C` / `Ctrl + V` copy/paste selected drawing(s). | [ ] |
| P2-30 | **Delete & nudge:** `Delete`, `Backspace` or middle-wheel click removes selected drawing(s); `ArrowLeft/Right/Up/Down` nudge a selected drawing by 1 bar horizontally / 1 min tick vertically; each edit is undoable/redoable. | [x] |
| P2-31 | **Tool shortcuts:** `Alt+T` Trendline, `Alt+H` Horizontal line, `Alt+J` Horizontal ray, `Alt+V` Vertical line, `Alt+C` Crossline, `Alt+F` Fib retracement, `Alt+Shift+R` Rectangle, `Ctrl+Alt+H` Hide all drawings, plus `Alt+N` text note and `Alt+W` / `Ctrl+Alt+W` watchlist shortcuts where applicable. Tooltips/flyouts show OChart's bound shortcut. | [x] |
| P2-32 | **Eraser + Ctrl:** with Eraser cursor, drag erases drawings under the stroke; `Ctrl + Eraser` partially erases (cuts a polyline/path/brush into pieces or removes touched segments). | [x] |

---

## P3 — Timeframes and data accuracy (Priority 3)

### P3-A — Full interval set, custom entry, favourites

| ID | Source | Behaviour and observable pass criteria | Status |
|---|---|---|---|
| P3-01 | `[LIVE]` | **Seconds:** `1s, 5s, 10s, 15s, 30s, 45s` in the interval dropdown grouped under SECONDS. | [x] |
| P3-02 | `[LIVE]` | **Minutes:** `1m, 2m, 3m, 5m, 10m, 15m, 30m, 45m` grouped under MINUTES. | [x] |
| P3-03 | `[LIVE]` | **Hours:** `1h, 2h, 3h, 4h` grouped under HOURS. | [x] |
| P3-04 | `[LIVE]` | **Days and longer:** `1D, 1W, 1M, 3M, 6M, 12M` grouped under DAYS. | [x] |
| P3-05 | `[LIVE]` | **Ticks:** `1T, 10T, 100T, 1000T` grouped under TICKS; disabled with an explanatory note when the active data source has no trade feed. | [x] |
| P3-06 | `[LIVE]` | **Ranges:** `1R, 10R, 100R, 1000R` grouped under RANGES; disabled with an explanatory note when the active data source has no trade feed. | [x] |
| P3-07 | `[LIVE+HELP]` | **Custom interval entry:** the textbox "Search or add: 5m, 2h, 1D" (`[LIVE]`) accepts arbitrary `<n>s`, `<n>m`, `<n>h`, `<n>D`, `<n>W`, `<n>T`, `<n>R` (validated bounds) and applies the interval (`[HELP]`; custom intervals are paywalled on the live site, so this criterion rests on help/docs); invalid text shows an inline error. Number keys / Comma also switch intervals per shortcuts. | [x] |
| P3-08 | `[LIVE]` + owner requirement | **Starred favourites:** Edit list view (`[LIVE]`: interval checkboxes and star buttons) lets the user star/unstar intervals; favorites persist across restarts (owner requirement) and appear in the compact dropdown. **Default favorites:** `1m, 5m, 15m, 1h, 4h, 1D, 1W, 1M`. | [x] |

### P3-B — Accuracy, source fidelity, session rules

| ID | Source | Behaviour and observable pass criteria | Status |
|---|---|---|---|
| P3-09 | `[HELP]` | **Exchange session alignment:** higher timeframes (D/W/M/3M/6M/12M and sub-day intervals where the venue publishes session rules) align candle boundaries to the exchange's session rules, not naive epoch multiples; weekly/monthly labels match the exchange's calendar. | [x] |
| P3-10 | `[HELP]` | **Finest reliable source:** build each interval from the finest reliable source data available for the venue (trade data for tick/range; 1m or finer candle/trade source for time intervals), with deterministic, gap-free UTC/session bucket aggregation; no lookahead. | [x] |
| P3-11 | `[HELP]` | **Tick bars from trade data:** `nT` bars contain exactly `n` trades (open = first trade price, close = nth trade price, high/low = extrema, volume = summed base quantity, time = first trade time), built from raw trades only — never from candles. | [x] |
| P3-12 | `[HELP]` | **Range bars from trade data:** `nR` bars close when price moves `n` minimum ticks in minimum-tick units from the bar's reference price (open = first trade, high/low track price, close = triggering trade, volume = summed quantity, time = first trade time), built from raw trades only — never synthesized from candles. | [x] |
| P3-13 | `[LIVE+HELP]` | **No invented bars:** when a source offers little or no second/tick/range history, show the exact available range with an honest history-start marker and capability note; never invent, interpolate or backfill synthetic bars. Disabled intervals state why. | [ ] |
| P3-14 | OChart verification requirement | **OHLCV accuracy vs exchange:** for each supported venue and market type, compare OChart's aggregated OHLCV against the exchange's own candles for the same symbol and interval within the venue's tick-size/precision tolerance; record exact counts and mismatches in `docs/testing.md`. | [ ] |
| P3-15 | OChart verification requirement | **Realtime consistency:** live forming bars of every supported interval update in place from the same source as history, close exactly once, and match the exchange's forming values; no duplicates, no history rewrite on reconnect. | [ ] |

---

## Notes on scope and evidence

- Indicators, strategies, Pine Script, backtesting, account/trading, social ideas, and community posting are out of scope for this run.
- `[HELP]` items whose live counterpart could not be exercised on tradingview.com/chart/ (e.g. range bars and tick bars need a venue with sufficient trade history; custom intervals are paywalled on the live site) must be marked as such in the QA evidence and verified against the exchange's own endpoints/docs where possible.
- Any item that fails after three genuinely different approaches is recorded on its issue with what was tried, left open, and reported to the owner — never silently closed.
- Issue #140 records the v1-unavailable parts of P1-11 explicitly in [shortcuts.md](shortcuts.md) (`Alt+G`, `Alt+Click`, `Shift+F`, instant letter/number/Comma switching) rather than binding inert toggles; `Ctrl+Double-click` maps to the implemented plot double-click maximize/restore gesture. `[x]` boxes remain reserved for the running-app QA pass in #130.
