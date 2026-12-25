# OChart Shell Wireframes

> **Status:** M0 draft (2026-12-25, issue #7) - text wireframes and behavior notes, not pixel-perfect mockups. Tokens referenced here are defined in [tokens.md](tokens.md); keyboard, focus, contrast and UIA rules live in [accessibility.md](accessibility.md). All dimensions are logical DIPs at 100% DPI and text scale 1.0; multiply by `dpi_scale` at layout.
>
> Scope: the M3 app shell (issue #23) and the M6/M7 surfaces that already shape it (alerts dialog, replay chrome). Sizes target the default 1920x1080 window; reflow rules cover the 1024x640 logical minimum.

## 1. Shell layout

```text
+------------------------------------------------------------------------------------------------------+
| (O) [ BTC/USDT  search v ] | [1m v] [+ Indicator] [Layout] [Replay] [Alerts] [*]         [_] [o] [X] |
+------------------------------------------------------------------------------------------------------+
| Watchlist      [+] [..]  | Pane 1: BTC/USDT Binance 1m  +SMA 20 64,102  O H L C +0.18% [..]    |  C  |
| Symbol        Last  Chg% | +-----------------------------------------------------------------+ |     |
| BTC/USDT    64,231 +0.18%| |                     chart plot                          64,300  | |  L  |
| ETH/USDT     3,182 -0.42%| |   ..................................................    64,200  | |     |
| SOL/USDT       142 +1.07%| |   candles + overlays + studies                          64,100  | |  R  |
| ... (1,000 rows)         | |   ..................................................    64,000  | |     |
|                          | |   volume lane at bottom 20%                                     | |  H  |
|                          | +-----------------------------------------------------------------+ |     |
|                          | ======================= splitter (6px) ============================ |  V  |
| selected row: bg +       | Pane 2: RSI 14  56.4                                           [..] |     |
| 2px accent bar + bold    | +-----------------------------------------------------------------+ |  [] |
|                          | |   RSI plot                                                      | |     |
|                          | +-----------------------------------------------------------------+ |     |
| scrollbar overlays right |   time axis 14:00   14:15   14:30   14:45   15:00  (bottom pane)    |     |
| edge (10px, no gutter)   |                                                                     |  F  |
|                          |                                                                     |     |
| [ + Add symbol... ]      |                                                                     |  T  |
|                          |                                                                     |     |
|                          |                                                                     |  M  |
|                          |                                                                     | --- |
|                          |                                                                     | eye |
|                          |                                                                     | lock|
+--------------------------+---------------------------------------------------------------------+-----+
| [dot] LIVE  Binance BTC/USDT 1m | UTC | Delay 0.0s | 14:32:05 | Replay: off | 1 job                  |
+------------------------------------------------------------------------------------------------------+
```

```text
DIP widths at 1920x1080:  watchlist 248 + splitter 6 + chart column 1666 (44 tool rail + 1622 chart/plot area); status strip 24 at bottom
Heights: top bar 40 | chart pane header 28 | time axis 24 | splitter 6 | status strip 24
```

| Region | Default size | Owns | Collapsible |
|---|---|---|---|
| Top bar (title + toolbar) | 40 high, full width | App menu, symbol search, timeframe, add indicator, layout, replay, alerts, settings, caption buttons | No |
| Left watchlist | 248 wide (180-420), full height between bars | Watchlist selector, sort headers, virtualized rows, add-symbol row | Yes: `Ctrl+B`, splitter, or drag edge to 0 |
| Chart column | Flex | Replay bar (when active), stacked chart panes, drawing tool rail at right edge | No |
| Pane header | 28 per pane | Title, venue, timeframe, study legend, OHLC readout, feed chip, pane menu | No |
| Time axis | 24, bottom-most pane only | Shared time scale labels for all panes | No |
| Right tool rail | 44 wide | Drawing tools, hide-all and lock toggles | With chart column only in v1 |
| Status strip | 24 high, full width | Feed state, timezone, data delay, clock, replay segment, jobs, alerts badge | No |

**Window chrome.** The top bar is the title bar (client-area chrome): every point in the top bar that is not an interactive control is a drag region (platform hit-test returns `HTCAPTION`); double-click toggles maximize; native snap behavior applies. Caption buttons sit at the far right: minimize, max/restore, close, each 46x40 DIP, full bar height. Close hover fill is `color.status.danger` with a `#FFFFFF` glyph; the other two hover with `color.bg.hover`. The app menu button `(O)` opens the main menu: Import data..., Export workspace..., Layouts, Settings, Keyboard shortcuts, About OChart, Exit.

**Reflow rules.**

- Window minimum: 1024x640 logical. Below 1360 DIP width, top-bar text labels for Add indicator, Layout, Replay, Alerts and Settings collapse to 28x28 icon buttons with tooltips; the symbol box shrinks from 280 to 160 minimum; timeframe keeps its label.
- Watchlist collapses to 0 width via `Ctrl+B`; the splitter stays reachable through the command palette ("Toggle watchlist") and the View area of the app menu.
- Pane header: legend shows at most two study items when the pane is narrower than 800 DIP, then `+N more`; the OHLC readout collapses to `C 64,231.5 +0.18%` below 720 DIP pane width; below 480 DIP the readout is hidden and remains available through UIA and the crosshair.
- Dialogs are `min(token width, window width - 32)`; body scrolls above 85% of window height; header and footer stay fixed.

## 2. Top bar (title bar)

| Control | Size | Default label | Behavior | Shortcut |
|---|---|---|---|---|
| App menu | 36x40 icon button | `(O)` mark | Opens the main menu below-left | `Alt+F` then menu keys; `F10` focuses top bar |
| Symbol box | 200-280 x 28 | Active pane symbol, e.g. `BTC/USDT` with search glyph and chevron | Click or `Ctrl+Shift+S` opens the search popover (section 2.1); typing filters; Esc restores | `Ctrl+Shift+S` |
| Timeframe select | 56 x 28 | `1m` | Dropdown of 1m, 5m, 15m, 30m, 1h, 4h, 1d, 1w; applies to the active pane | Chart-local `1`-`8` |
| Add indicator | 28 high, icon + label | `+ Indicator` | Opens the indicator picker: search field + the built-in studies (SMA, EMA, VWAP, Bollinger Bands, RSI, MACD, ATR, Stochastic, Volume) with placement hint (Overlay / Own pane); picking adds it to the active pane and opens its settings inline | - |
| Layout | 28 high, icon + label | `Layout` | Menu: saved layouts (single pane default, split presets), New layout, Rename, Duplicate, Delete, Reset layout | - |
| Replay | 28 high, icon + label | `Replay` | Implemented in the merged app: opens the **Start replay** dialog (first/current last bar, or date/Unix ms/bar number), then shows the replay bar (section 6). While replay is active the button toggles play/pause. Active state: accent replay bar/chrome plus `REPLAY` chip on the replayed pane | No default key chord (M0 target `Ctrl+Shift+R`); palette `app.replay`/`replay.exit`; keys in [docs/shortcuts.md](../shortcuts.md) |
| Alerts | 28 high, icon + label | `Alerts` | Opens the alerts panel (section 11; full behavior M6, issue #24). Shows a count badge when active alerts exist | `Ctrl+Shift+A` opens New alert |
| Settings | 28x28 icon button | Gear | Opens the Settings dialog | `Ctrl+,` |
| Caption buttons | 46x40 each | `_` `o` `X` | Minimize, max/restore, close (platform-provided hit zones) | `Alt+F4` closes |

While replay is active, the symbol box, timeframe select, Add indicator and Layout are disabled (tooltip "Exit replay to change ..."), because the replay cursor is bound to the series and timeframe.

### 2.1 Symbol search popover

Anchored under the symbol box, width 360 DIP (min 320), max height 400 DIP, `elevation.1`. The field keeps focus while results filter; the popover opens on focus/click/typing and closes on Esc, focus loss or selection.

```text
+--------------------------------------------------------+
| Search symbol...  eth                                  |
+--------------------------------------------------------+
| SYMBOLS                                                |
| > ETH/USDT   Binance    3,182.40    -0.42% v           |
|   ETH/BTC    Binance    0.04931     +0.10%             |
|   ETH/USD    Coinbase   3,181.90    -0.39%             |
| RECENT                                                 |
|   BTC/USDT   Binance   64,231.50    +0.18%             |
+--------------------------------------------------------+
| Enter open in active pane  Ctrl+Enter new pane  Esc    |
+--------------------------------------------------------+
```

- Result row (32 DIP): symbol (600, primary), venue (secondary), last price (numeric, right), change % with direction arrow (right). Rows are grouped: matching symbols first (`SYMBOLS`), then `RECENT`.
- Empty query shows recent symbols and the hint "Type to search symbols...". No match: `No symbols match "xyz"` plus hint "Check the spelling or add the venue in Settings > Data & Feeds."
- Enter opens the symbol in the active pane; `Ctrl+Enter` opens it in a new pane below the active pane; `Up/Down` moves the highlighted row (selection follows highlight, UIA SelectionItem events); clicking a row opens it.
- Loading state: one 28 DIP row with a static busy glyph + "Searching symbols..." (instant under reduced motion); prior results stay dimmed until replaced.
- The popover never covers the focused field and is not a modal: Tab leaves it and closes it.

## 3. Left watchlist

```text
+--------------------------------------------+
| Watchlist (v)                  [+] [..]    |
+--------------------------------------------+
| Symbol               Last         Chg%     |
| BTC/USDT        64,231.50      +0.18% ^    |
| > ETH/USDT       3,182.40      -0.42% v    |
| SOL/USDT           142.07      +1.07% ^    |
| ...                                        |
| [ + Add symbol...                     ]    |
+--------------------------------------------+
```

| Element | Size | Behavior |
|---|---|---|
| Header row | 32 | Watchlist selector dropdown (`Watchlist v`, multiple watchlists in v1), add-symbol button (opens symbol search popover at the watchlist), overflow menu (`..`): Rename, New watchlist, Delete watchlist, Export symbols |
| Column header | 24 | Sortable buttons `Symbol`, `Last`, `Chg%`; accent arrow (^ / v) marks the active sort; order persisted per watchlist |
| Data row | 28 | Left edge of selected row has a 2px `color.accent.default` bar; symbol 600 weight when selected; Last and Chg% right-aligned with tabular figures |
| Change cell | - | Always signed text plus arrow glyph: `+0.18% ^` in `color.chart.up`, `-0.42% v` in `color.chart.down`, `0.00% =` in `color.chart.neutral` |
| Tick update | - | Value text and arrow update immediately; optional 600 ms row tint flash in the direction color, disabled under reduced motion |
| Add row | 28, pinned last | `+ Add symbol...` opens the symbol search popover; Enter adds the symbol and closes the popover |
| Scrollbar | 10 overlay | No reserved gutter; visible on hover, scroll and while the list has keyboard focus; thumb 6 with 2px inset |

**States.** Selected (bg + accent bar + 600 weight) and hover (`color.bg.hover`) can combine with focus (dual ring drawn outside the row inside a 4px gutter). Empty watchlist: centered empty state in the panel ("No symbols yet" + primary button `Add symbol`). Row error (no data yet for a symbol): symbol keeps normal text, a 12 DIP warning glyph with tooltip "No data received yet" appears at the row end; row stays selectable. Per-row feed state is not shown in the list (the feed chip lives in the pane header and status strip).

**Virtualization note (1,000-row requirement).**

- Fixed 28 DIP row height; the list renders only the visible window plus 4 overscan rows above and below. At 1920x1080 the list viewport is about 932 DIP, so about 33 rows are visible and about 42 rows (4%) are realized for a 1,000-row watchlist.
- Row content is looked up by `SymbolId` (stable key), never by row index. Selection is stored as `SymbolId`; sorting and tick updates do not move or lose the selection or scroll position.
- Live ticks update cached row data and mark only visible rows dirty; the list never re-sorts automatically on tick, only on explicit sort or user action.
- `PageUp`/`PageDown` move one viewport minus one row; `Home`/`End` jump to first/last row; scrolling has no inertia or smooth animation in v1.
- UIA: the list exposes `VirtualizedItemPattern.Realize` for off-screen rows so screen readers can enumerate all 1,000 items on demand.
- Budget reference: 1,000-row scroll at 60 fps in M3 (plan exit criterion); the virtualized list must not allocate per-row widgets for unrealized rows.

**Keyboard and pointer.** `Up/Down` moves selection; `Enter` opens the selected symbol in the active pane; `Ctrl+Enter` opens it in a new pane below; `Insert` opens add-symbol; `Delete` removes the selected symbol and shows an Undo toast; `Shift+F10` or the context-menu key opens the row menu: Open in active pane, Open in new pane below, Create alert..., Copy symbol, Remove from watchlist. Double-click opens the symbol. Drag-reordering of watchlist rows is out of scope for v1.

## 4. Right drawing tool rail

```text
+------+
|  C   |
|  /   |
|  ->  |
|  --  |
|  |   |
|  []  |
|  F   |
|  T   |
|  M   |
+------+
| eye  |
| lock |
+------+
```

| # | Tool | Behavior | Output |
|---|---|---|---|
| 1 | Cursor | Default. Selects, moves, edits drawings; hover shows crosshair cursor on the plot | - |
| 2 | Trend line | Drag from anchor A to anchor B; snaps to nearest OHLC when within 8 DIP of a bar | 2-anchor ray-free segment |
| 3 | Ray | Same as trend line, extends right | 2-anchor ray |
| 4 | Horizontal line | Click places a price-anchored line across the pane | 1 price anchor |
| 5 | Vertical line | Click places a time-anchored line across the pane | 1 time anchor |
| 6 | Rectangle | Drag opposite corners | 2 time/price anchors |
| 7 | Fibonacci retracement | Drag from swing A to swing B; levels 0, 0.236, 0.382, 0.5, 0.618, 0.786, 1 with price/percent labels at the right edge | 2 anchors + direction |
| 8 | Text | Click places a text caret; type; Ctrl+Enter commits, Esc cancels | time/price anchor + text |
| 9 | Measure | Drag A to B; shows delta price, delta %, bar count and elapsed time in an overlay box | transient (not persisted) |
| - | Hide all drawings | Toggle (eye). When on, drawings are hidden in all panes; drawings stay in the workspace | toggle |
| - | Lock drawings | Toggle (lock). When on, drawings cannot be selected, moved or edited; tools show a locked tooltip and do nothing | toggle |

- Rail buttons are 32x32 (icon 20), centered with 6 DIP side margins, gap 4, an 8 DIP gap with a 1px inset divider before the two toggles. Tooltips open to the left, 400 ms delay, with the tool name and its hint ("Click two points", "Click a price level", ...).
- Active tool: `color.bg.active` fill + 2px `color.accent.default` bar on the rail's left edge + `color.accent.text` icon. Hover: `color.bg.hover`. Toggles show checked state with `color.accent.subtle` fill and an accent icon plus UIA ToggleState.
- Placement is **single-shot**: after a drawing is placed (or after Esc cancels), the rail returns to Cursor. Text entry keeps focus in the chart text editor until committed or cancelled.
- In replay, tools stay enabled; any part of a drawing at a time later than the replay cursor is clipped, not rendered and not hit-testable (no anchors to the right of the cursor can be created or edited).
- Selecting a drawing shows 8x8 handles (`color.chart.selection` stroke 2 with `color.chart.handle.fill` interior) at anchors/midpoints; `Delete` removes it (undoable); right-click opens: Properties, Duplicate, Lock, Hide, Delete.

## 5. Chart pane chrome

**Pane header (28 DIP).** Left to right: symbol (`type.smallStrong`, `color.text.primary`), venue (`type.small`, `color.text.secondary`), active timeframe (`type.small`, secondary), 1px divider, study legend items (8x8 color swatch + label + latest value, e.g. `+ SMA 20 64,102.4`; study name secondary, value numeric primary), flexible spacer, feed chip when the pane's feed state is not `live` (glyph + uppercase label, section 7), OHLC readout, pane menu button 24x24 (`..`). The active pane is marked by a 2px `color.accent.default` underline across its header; inactive pane titles use `color.text.secondary`. Header text never overlaps: legend truncates with ellipsis and `+N more`, readout collapses (section 1).

- OHLC readout: `O 64,118.0  H 64,250.5  L 64,050.0  C 64,231.5  +0.18% ^  Vol 12.4K` for the last bar, or for the bar under the crosshair while it is active (labels `color.text.muted`, values primary, change colored + arrow).
- Pane menu (`..`): Add indicator here, Add pane below, Pane settings, Move pane up, Move pane down, Maximize pane, Remove pane (confirmation when the pane has studies), Remove all studies.

```text
+----------------------------------------------------------------------------------------------+
| Pane 1 (28): BTC/USDT Binance 1m  +SMA 20 64,102.4  +EMA 50 63,980.1  O H L C +0.18% [..]    |
+----------------------------------------------------------------------------------------------+
|    ............................................................             |  64,300        |
|    (candles, overlays, drawings)                         - last price -     |  64,231.5      |
|    ............................................................             |  64,200        |
|    ............................................................             |  64,100        |
|    [ volume lane (bottom 20% of pane) ]                                     |                |
|    (no time axis: bottom-most pane only)                                    |                |
+----------------------------------------------------------------------------------------------+
+======================= splitter 6 DIP (drag / focusable, hit area 8) ========================+
| Pane 2 (28): RSI 14   56.4    +RSI 9   52.1                                          [..]    |
+----------------------------------------------------------------------------------------------+
|    ............................................................             |  70            |
|    (RSI plot, own pane, own price axis)                                     |  50            |
|    ............................................................             |  30            |
|    14:00           14:15           14:30           14:45           15:00                     |
+----------------------------------------------------------------------------------------------+
```

**Pane body and axes.**

- Plot area uses `color.chart.background`. Price axis on the right: width = widest visible label + 12 DIP, minimum 56 DIP, snapped to 4 DIP; labels `type.caption` numeric in `color.chart.axis.text`; axis line 1px `color.chart.axis.line`.
- Time axis (24 DIP) only on the bottom-most pane; it spans the plot width; the price-axis corner stays empty (`color.chart.background`). All panes share one time scale by default.
- Main pane may show a volume lane in its bottom 20% (no separate header). Each study with `PlotPlacement::OwnPane` gets its own pane with its own price axis and header legend.
- Last-price line: 1px dashed line across the pane at the last close in the direction color (up/down/neutral) with a tag on the price axis (`color.chart.up`/`down`/`neutral` fill, label color `color.chart.up.label`/`down.label` or crosshair label colors for neutral).
- Alert lines: 1px dashed `color.chart.alert` across the pane with a bell tag on the price axis (same glyph + text tooltip "Alert: crosses above 64,500.00").
- Crosshair: dashed `color.chart.crosshair` lines at pointer or keyboard crosshair position; both axis tags use `color.chart.crosshair.label.bg`/`.text`. Crosshair snapping follows M2 engine rules (OHLC snap within 6 DIP vertically, bar center horizontally).
- Panes stack vertically with 6 DIP splitters (1px `color.border.default` line, 8 DIP hit area, 24x4 grip centered shown on hover/focus/press). Splitters are focusable: `Up/Down` adjusts by 8 DIP (`Shift`: 32 DIP), `Home/End` min/max, `Enter` restores the default split. Double-click resets to default. Minimum pane height = 28 header + 72 plot + (24 time axis if bottom-most). Pane heights persist per layout as ratios.
- Focus enters a pane stack at its most recently focused pane; the focused stack gets the dual focus ring inset around the plot + header; the active pane underline is independent of focus.

**Pane states.**

| State | Pane header | Plot body | Actions |
|---|---|---|---|
| Loading (first load) | Title + venue + timeframe; static busy glyph + "Loading" chip | Centered static busy glyph + "Loading history..." text (spinner only with full motion) | Cancel via pane menu (superseded requests cancel automatically) |
| Empty (no data) | Title + venue + timeframe | Centered "No bars for this range" + secondary hint | `Retry`, `Change symbol` |
| Error (venue/network) | Error chip (glyph + "ERROR") | Centered icon + "Couldn't load BTC/USDT from Binance" + short reason (redacted, no URLs with secrets) | `Retry`, `Feed details` |
| Offline with cache | Feed chip `OFFLINE` | Cached bars shown; 24 DIP inline banner at top of plot: icon + "Offline - showing cached data, last updated 14:05 UTC" | `Reconnect` in feed details; cached data never styled as live |
| Replay | Feed chip `REPLAY`, replay bar above pane stack | Bars only up to the cursor; cursor line + tag | Replay bar controls (section 6) |

## 6. Replay mode chrome (M7, issue #25)

```text
+--------------------------------------------------------------------------------------------------+
| [Exit replay] |< < [Pause] > >|  Bar 148 / 320  12 Dec 14:32 UTC  [Jump to date...] [1x v]       |
+------------------------------+-------------------------------------------------------------------+
| BTC/USDT Binance 1m [REPLAY] +SMA 20 64,102  O 64,118 H 64,250.5 L 64,050 C 64,231.5 +0.18% [..] |
+--------------------------------------------------------------------------------------------------+
|   replay plot: only bars with time <= cursor are rendered; the last visible bar is the cursor    |
|   replay cursor: 1px solid accent line + axis tag; no bars, ticks or drawing anchors to the      |
|   right of the cursor are drawn or hit-testable                                                  |
+--------------------------------------------------------------------------------------------------+
```

```text
 playing    [Exit replay] |< < [Pause] > >|  Bar 148 / 320  12 Dec 14:32 UTC  [Jump to date...] [1x v]
 buffering  [Exit replay] |< < [busy ] > >|  Bar 162 / 320  BUFFERING: loading bars 14:41-14:50 UTC...
 end        [Exit replay] |< < [Play ] > >|  Bar 320 / 320  End of data (auto-paused)  [Jump to date...]
```

- **Entry.** Pressing `Replay` in the top bar (or palette `app.replay`; M0 target `Ctrl+Shift+R` is not bound in the shipped app) opens the Start replay dialog: start at first bar, current last bar, or a date/Unix-ms/bar number (see [docs/user-guide.md](../user-guide.md) section 10). Starting enters replay with the cursor at the chosen bar; the replay bar appears at the top of the chart column.
- **Replay bar** (36 DIP, top of the chart column under the top bar, above the pane stack; it pushes the pane stack down and is not a floating overlay). Left: `Exit replay` button. Transport: `|<` jump to replay start, `<` step back 1 bar, `[Play]`/`[Pause]`, `>` step forward 1 bar, `>|` jump to the end of the loaded range. Position text `Bar 148 / 320` (cursor index / bars in the replay range) and `12 Dec 14:32 UTC` (cursor bar open time). `Jump to date...` opens a UTC date/time picker (initial focus in the date field, `Enter` confirms, `Esc` cancels) and moves the cursor to the bar at that time (the last bar with `time <= target`); a jump never skips or duplicates a bar and is disabled while buffering. Speed select offers `1x`, `2x`, `5x`, `10x`, `50x` (default `1x`), applied immediately to running playback. Buttons are 32x28 with 16 DIP icons; `Jump to date...` and the speed select stay enabled while playing.
- **Playback semantics.** The engine's elapsed-time scheduler computes which bars are revealed from actual elapsed time, so timer jitter, sleep/resume or stalls never skip or duplicate bars; pause takes effect immediately and freezes the cursor. Playback reveals closed bars only, and engine, studies and alert evaluation treat the cursor bar as closed and never read a bar to the right of the cursor (no-lookahead canary, #25). Live feed updates buffer separately and never enter the replay view; drawings stay visible (clipped at the cursor, section 4) and study caches rebuild deterministically as bars reveal.
- **Auto-pause at end.** When the cursor reaches the last bar of the replay range (the loaded range end or the user's chosen range end), playback pauses automatically, the position text shows `End of data`, and `Play` is disabled until the user jumps to an earlier date/bar or extends the loaded range. There is no wrap-around.
- **Buffering / loading state.** If the next reveal needs bars that are not loaded yet, playback enters an explicit `BUFFERING` state instead of skipping: the replay bar shows a static busy glyph (rotating spinner only in full-motion mode) + `Loading bars 14:41-14:50 UTC...` with a progress hint when the total is known, `Play` is disabled, and the cursor holds on the last revealed bar. `Cancel` stops waiting and returns to paused at the held cursor. When the bars arrive, playback resumes from the held cursor without skipping or duplicating. If the load fails, the replay bar shows error text + `Retry` (and `Cancel`), still paused at the held cursor. The status strip replay segment reads `REPLAY - buffering` while waiting; buffering is a replay-transport state, not one of the six feed states.
- **No-lookahead rendering.** Every bar, axis tick, study value, last-price tag and drawing segment to the right of the cursor is absent from the display list and from hit-testing (engine `ReplayView` guarantee, canary-tested in #25). The replay cursor line is a 1px solid `color.accent.default` line with an axis tag in `color.bg.selected`/`color.text.primary`.
- **While replay is active.** The status strip adds a `REPLAY` segment. Top-bar symbol, timeframe, Add indicator and Layout controls are disabled. The Alerts button stays enabled, but "New alert" is disabled with tooltip "Alerts do not fire in replay"; existing alerts are listed read-only during replay (replay playback never sends live notifications or webhook deliveries).
- **Keyboard (reserved for M7).** `Space` play/pause when the replay bar or chart is focused, `Left/Right` step 1 bar (`Shift`: 10 bars), `Ctrl+Left/Right` pan 10% (`Ctrl+Shift`: 50%), `Home/End` jump to start/end of the replay range, `Esc` exits replay immediately and returns focus to the chart. `Tab` order in the replay bar follows its visual order; transport buttons are standard buttons and the speed select is a combobox.

## 7. Status strip and feed states

```text
+------------------------------------------------------------------------------------------------------+
| (dot) LIVE  Binance BTC/USDT 1m | UTC v | Delay 0.0s | 14:32:05 | Replay: off | 1 job v              |
| (>>) RECONNECTING  Binance BTC/USDT 1m (retry 2/6, next 3s) | UTC v | Last bar 14:31 | +2 feeds      |
| (play) REPLAY  Binance BTC/USDT 1m | UTC v | Cursor 12 Dec 14:32 | 1x | 1 job v                      |
+------------------------------------------------------------------------------------------------------+
```

**Segments (left to right).**

| Segment | Content | Interaction |
|---|---|---|
| Feed state | Feed glyph + uppercase label + `Venue SYMBOL TF`; shows the active pane's feed | Button: opens feed details popover (below) |
| Degraded counter | `+N feeds degraded` when any other pane's feed is not live | Button: opens feed details list for all panes |
| Replay (only when active) | Replay glyph + `REPLAY` + `Cursor 12 Dec 14:32` + speed (`1x`...`50x`); reads `REPLAY - buffering` while waiting for bars | Button: focuses the replay bar |
| Timezone | `UTC v` - display timezone for all axes (view-only; stored data stays UTC) | Select: searchable timezone list from bundled IANA tzdata; changes axes immediately |
| Data delay | `Delay 0.0s` when live; `Delayed 1.2s` (feed.delayed); `Last update 14:05:12 (3m ago)` when stale/offline | Plain text; full detail in feed popover |
| Clock | `14:32:05` local-to-timezone wall clock (display only) | None |
| Jobs | Static busy glyph + `1 job` while background jobs run (imports, history loads) | Button: job popover listing jobs with progress and Cancel |
| Recovery warning | Warning glyph + `Recovered` when the workspace was restored from backup/quarantine at startup | Button: opens recovery notice dialog; stays until acknowledged |

Non-interactive segments are not in the tab order. Each state combines **glyph + text label + color**; see the feed-state table in [accessibility.md](accessibility.md#6-never-color-alone).

**Feed state model.** The data layer computes the state (never the UI guessing); the UI renders it verbatim. State transitions are announced politely through UIA live regions. There are exactly six states:

| State | Glyph (16) | Label | Token | In pane header? | Meaning / detail shown in tooltip |
|---|---|---|---|---|---|
| live | filled dot with ring | `LIVE` | `color.feed.live` | No (status strip only) | Streaming; "Streaming from Binance - last update 0.4s ago" |
| reconnecting | two chasing arrows | `RECONNECTING` | `color.feed.reconnecting` | Yes, chip | "Connection lost 14:31:58 - retry 2 of 6 - next attempt in 3s"; cached bars stay visible, last-price line subdued |
| stale | hourglass | `STALE` | `color.feed.stale` | Yes, chip | Feed open but no new data within threshold: "No new data for 3m 12s - last bar 14:29 UTC" |
| delayed | clock with trailing dots | `DELAYED` | `color.feed.delayed` | Yes, chip | Streaming but behind venue time: "Venue data delayed by 1.2s" |
| offline | broken link | `OFFLINE` | `color.feed.offline` | Yes, chip + inline banner | "No connection - showing cached data, last updated 14:05 UTC" |
| replay | play bar with step notch | `REPLAY` | `color.feed.replay` | Yes, chip | "Replay - cursor 12 Dec 14:32 UTC" |

**Feed details popover** (opens above the strip, 360 DIP, `elevation.1`): one card per pane feed: state chip, venue, symbol, timeframe, last bar time (UTC), last update age, reconnect attempt info when reconnecting, `Reconnect now` button (enabled whenever the state is not `live`), and a muted line "Local use only - Binance terms snapshot 2026-12-25" (terms class from the adapter descriptor; full catalogue in `docs/data-sources.md`). A pane never silently reverts from `offline`/`stale`/`delayed` to `live` styling; the state comes only from data-layer events.

## 8. Command palette

Opened with `Ctrl+K` (or via app menu / "Command palette" command). Modal overlay (`color.bg.scrim`), panel width 640 (480 min), top offset 12% of window height, max height 440, `elevation.1`, `radius.md`. Focus moves to the input; Esc closes and restores focus to the previous element.

```text
+------------------------------------------------------------------------------+
| > create alert                                                               |
+------------------------------------------------------------------------------+
| COMMANDS                                                                     |
| > Create alert...                                   Ctrl+Shift+A             |
|   Import data...                                    Ctrl+Shift+I             |
|   Open Settings                                     Ctrl+,                   |
|   Toggle watchlist                                  Ctrl+B                   |
| SYMBOLS                                                                      |
|   ETH/USDT    Binance    3,182.40    -0.42% v                                |
|   ETH/BTC     Binance    0.04931     +0.10%                                  |
| SETTINGS                                                                     |
|   Appearance > Theme                                                         |
+------------------------------------------------------------------------------+
| Up/Down Navigate   Enter Run   Esc Close                9 results            |
+------------------------------------------------------------------------------+
```

- Sections in default (All) mode: `COMMANDS` (max 8, fuzzy match on the label), `SYMBOLS` (max 6, matched against the symbol catalog of enabled venues, in-memory recent symbols first), `SETTINGS` (max 4, deep links such as "Appearance > Theme"). Section headers are 11 DIP uppercase `color.text.muted` on 28 DIP rows.
- Result rows are 36 DIP: 16 DIP icon, label 13 DIP (matching characters in `color.accent.text`), right-aligned hint in 12 DIP `color.text.muted` (shortcut or venue/last/change). The selected row uses `color.bg.selected` + 2px accent bar and keeps text primary.
- Prefix modes typed in the input: `>` commands only, `@` symbols only, `#` settings only. The input placeholder switches accordingly ("Type a command...", "Search symbols...", "Search settings..."). In `@` mode up to 50 rows are shown, virtualized for more.
- Keyboard: `Up/Down` moves selection (wraps), `PageUp/PageDown` 8 rows, `Enter` runs, `Esc` closes, `Tab` inserts nothing and stays in the input. While the input has focus, no other global single-key shortcut fires. Enter on a symbol opens it in the active pane; `Ctrl+Enter` opens it in a new pane below.
- States: an empty query lists all commands, recent symbols and all settings; no matches: centered "No commands or symbols match ..." on a 72 DIP row; symbol search pending: 28 DIP row with static busy glyph + "Searching symbols..." under the SYMBOLS header, commands still selectable.
- Commands with unavailable actions are omitted from results (for example start replay before M7); commands whose action is blocked show the reason in the hint column and are skipped by arrow navigation. Footer shows result count and key hints; result count updates are announced politely (debounced 150 ms).
- Initial focus: search input. Results list exposes `List` + `ListItem` selection; the input carries `ComboBox` semantics with `ExpandCollapse` tied to results visibility.

## 9. Settings dialog

Modal, 760x560 DIP default (min 560x420, body scrolls), `elevation.2`, scrim. Title "Settings", close button 28x28 at top-right. Left vertical tab list (176 DIP): General, Appearance, Chart, Data & Feeds, Shortcuts; right content panel padded 20. Footer: `Reset to defaults` (left, resets the current tab and shows an Undo toast), `Close` (right, primary). All controls apply immediately, including live theme/motion preview; there is no OK/Apply step.

```text
+------------------------------------------------------------------------------+
| Settings                                                                     |
+---------------------+--------------------------------------------------------+
| > General           |  Appearance                                            |
|   Appearance        |                                                        |
|   Chart             |  Theme              [ Dark                 v ]         |
|   Data & Feeds      |  [x] Use Windows high contrast theme when active       |
|   Shortcuts         |  Reduced motion     [ Follow Windows       v ]         |
|                     |  Up/down colors     [ Green / Red          v ]         |
|                     |  [x] Show volume lane in main pane                     |
|                     |  [x] Show minor grid lines                             |
|                     |                                                        |
|                     |  Preview (uses the selected theme immediately):        |
|                     |  [candle strip]  [up/down swatches]  [feed chips]      |
+---------------------+--------------------------------------------------------+
| [Reset to defaults]                                  [Close]                 |
+------------------------------------------------------------------------------+
```

| Tab | Controls (M3 scope) |
|---|---|
| General | Confirm before removing a pane that contains studies (default on); Desktop notification when an alert fires while the window is unfocused (default on; delivery wired in M6); Restore last workspace and layout on start (checked, read-only in v1); Startup notice about recovered workspaces (read-only status line) |
| Appearance | Theme: Dark (default) / Light / High contrast dark / High contrast light; Use Windows high contrast theme when active (default on); Reduced motion: Follow Windows (default) / Always reduce / Never reduce; Color preview strip (candles up/down, selection, feed chips, focus ring) |
| Chart | Up/down colors: Green/Red (default), Blue/Orange (color-blind safe); Show volume lane in main pane (default on); Show minor grid lines (default on; disabled in HC); Display timezone default: UTC (the status strip timezone is the live control); Chart text: follows Windows text scaling (read-only note) |
| Data & Feeds | Read-only provider table: venue, status (enabled), terms class, terms snapshot date, wave; plain-language local-use notice ("OChart connects directly to public venue feeds from this PC. Data is for personal local use only; provider terms apply. OChart does not redistribute market data."); `Reset feed connections` button (reconnects and refetches; confirm first) |
| Shortcuts | Read-only, searchable shortcut table grouped by context (Global, Top bar, Watchlist, Chart, Dialogs, Replay M7) - mirrors [accessibility.md](accessibility.md#2-keyboard-map); search field filters rows |

Validation and notes: `Reset feed connections` confirms with a dialog whose primary action is "Cancel" (default focus) and a danger-styled "Reset connections". Empty search in Shortcuts shows "No shortcuts match". Vertical tab list uses Up/Down arrow navigation; Tab moves from the selected tab into the content panel and then to the footer.

## 10. Import dialog

Modal, 760x600 DIP, `elevation.2`. One dialog with three phases in the same frame: configure (below), progress, result. Accepts a file chosen with the platform file dialog or dropped onto the dialog/window (drag-and-drop shows a full-dialog drop highlight "Drop CSV or JSON to import").

```text
+------------------------------------------------------------------------------------+
| Import data - C:\data\btc_1m.csv                                      [X]          |
+------------------------------------------------------------------------------------+
| File        C:\data\btc_1m.csv   [Change...]   CSV  3.2 MB  50,000 rows            |
| Format      [Auto -> CSV  v]   Timestamp unit [Auto -> ms  v]   [UTC  v]           |
| Duplicates  [Keep latest  v]                                                       |
+------------------------------------------------------------------------------------+
| Column mapping                                                                     |
|   Time [timestamp v]   Open [open v]   High [high v]   Low [low v]                 |
|   Close [close v]   Volume [volume v]                                              |
+------------------------------------------------------------------------------------+
| Preview (first 5 valid rows)                                                       |
|   Time (UTC)          Open       High       Low        Close      Volume           |
|   2026-12-24 23:55    64,100.0   64,150.0   64,080.0   64,120.0   812              |
|   2026-12-24 23:56    64,120.0   64,180.0   64,110.0   64,160.0   654              |
|   2026-12-24 23:57    64,160.0   64,205.0   64,140.0   64,175.5   1,204            |
|   2026-12-24 23:58    64,175.5   64,230.0   64,170.0   64,215.0   987              |
|   2026-12-24 23:59    64,215.0   64,260.0   64,201.0   64,231.5   1,431            |
+------------------------------------------------------------------------------------+
| Dataset name  [btc_1m_2026_12          ] -> %LOCALAPPDATA%\OChart\datasets\        |
+------------------------------------------------------------------------------------+
| 12 rows will be skipped (show details)                  [Cancel]  [Import]         |
+------------------------------------------------------------------------------------+
```

- **Configure phase.** File row shows path, size, detected format and row count (row count may read "counting..." with static busy glyph until the scanner finishes; file pick is not blocked). Format override (Auto / CSV / JSON), timestamp unit (Auto / seconds / milliseconds / microseconds), naive timestamp timezone (default UTC; all stored data ends up UTC), duplicate policy (Keep latest default / Keep first / Reject). Column mapping dropdowns list source columns plus `(none)` (volume optional; time/open/high/low/close required, no duplicate mapping). Preview shows the first 5 valid rows (or all of them when fewer than 5 parse) and updates on mapping changes; parsing 100k rows stays on the worker.
- `Import` is disabled until the mapping is valid and at least one row parses; the footer summary states skipped rows ("12 rows will be skipped (show details)") and expands to the first 100 skipped rows with line number and reason. File-level errors replace the summary line with an inline danger banner (icon + text): unreadable file, unsupported format, exceeds row cap.
- **Progress phase.** Determinate 8 DIP progress bar (`color.accent.default` on `color.bg.active`), rows processed / total, current step text, `Cancel` button. Close (X) and Esc ask "Cancel import?" (Cancel is the default-focused safe action, "Stop import" danger-styled). Progress repaints at most every 1% or 100 ms. The app stays usable; the dialog is modal but cancelable.
- **Result phase.** Summary row (glyph + text, never color alone): `[ok] 49,981 bars imported | 7 duplicates removed | 12 rows skipped`; skipped-row list expandable; `Open chart` adds the dataset to the active pane and closes, `Import more` returns to the configure phase, `Close` closes. Completion is also reported by a toast ("Imported 49,981 bars into btc_1m_2026_12") and a polite UIA announcement. Zero accepted rows: danger banner "No valid rows found" + skipped list, `Open chart` hidden.

```text
+------------------------------------------------------------------------------------+
| Importing btc_1m.csv                                                   [X]         |
+------------------------------------------------------------------------------------+
| [############################-------------------------------]   18,400 / 50,000    |
| Validating bars and writing dataset...                           [Cancel]          |
+------------------------------------------------------------------------------------+
```

```text
+------------------------------------------------------------------------------------+
| Import complete - btc_1m_2026_12                                       [X]         |
+------------------------------------------------------------------------------------+
| [ok] 49,981 bars imported  |  7 duplicates removed  |  12 rows skipped             |
| > Skipped rows (12)                                                                |
|     line 41:  invalid high: high < low                                             |
|     line 118: non-numeric volume                                                   |
+------------------------------------------------------------------------------------+
| [Open chart]                                              [Import more] [Close]    |
+------------------------------------------------------------------------------------+
```

## 11. Alert dialog and alerts panel (M6, issue #24)

Create/edit alert dialog: modal, 520 DIP wide (`size.dialog.md`), `elevation.2`. Title "New alert - BTC/USDT" with subtitle "Binance 1m (active pane)". Opened from the Alerts panel "New alert", the app menu, the watchlist/pane context menu, or `Ctrl+Shift+A`; the same dialog edits an existing rule (title "Edit alert"). An alert's level line on the chart can also be dragged (prices snap to the instrument tick) and releasing commits through the same validation as the Price field.

```text
+------------------------------------------------------------------+
| New alert - BTC/USDT   Binance  1m  (active pane)                |
+------------------------------------------------------------------+
| Condition  [Price crosses above       v]                         |
| Price      [64,500.00          ]        last 64,231.50           |
| Mode       [Every crossing        v]                             |
| Note       [                   ]        optional                 |
+------------------------------------------------------------------+
| Notify     [x] In-app  [x] Desktop  [x] Sound                    |
+------------------------------------------------------------------+
| > Webhook (optional)                                             |
|   URL      [https://...                               ]          |
|   Secret   [********               ]  stored via DPAPI           |
|   [ ] Allow local/private endpoints (default off)                |
|   [Send test] signed test; result inline; secret hidden          |
+------------------------------------------------------------------+
| Evaluated on 1m bar close. Fires at most once per rule,          |
| bar and condition. Missed while closed: [Notify once v]          |
+------------------------------------------------------------------+
| [Cancel]                                        [Create alert]   |
+------------------------------------------------------------------+
```

```text
+------------------------------------------------------------------------+
| Alerts                                                            [X]  |
| [ + New alert ]   [x] Sound   [All v]                                  |
+------------------------------------------------------------------------+
| ACTIVE                                                                 |
|  (armed) BTC/USDT  Crosses above 64,500.00   Every crossing  [on] [..] |
|  (armed) ETH/USDT  Crosses either side of 3,200.00  Once     [on] [..] |
+------------------------------------------------------------------------+
| HISTORY                                                                |
|  (hit)  12 Dec 14:32  BTC/USDT  Crossed above 64,500.00 at 64,512.00   |
|         In-app sent | Desktop sent | Webhook delivered  [v attempts]   |
|           #1 14:32:01  hook.example.com  200  240 ms  delivered        |
|           #2 14:32:04  hook.example.com  503  180 ms  retry 1/3 (2 s)  |
|           #3 14:32:09  hook.example.com  200  205 ms  delivered        |
|  (hit)  12 Dec 11:05  ETH/USDT  Crossed below 3,200.00 at 3,198.40     |
|         In-app sent | Desktop sent | Webhook failed after 3 attempts   |
|  (miss) 09 Dec 08:15  SOL/USDT  Crossed below 140.00 at 139.20         |
|         Missed while closed (notified once at next launch)             |
+------------------------------------------------------------------------+
```

| Field | Control | Rules |
|---|---|---|
| Condition | Select: `Price crosses above`, `Price crosses below`, `Price crosses either side (both)` | Bar-close evaluation only in v1: a trigger is a bar close that crosses the level relative to the previous evaluated close (a touch without crossing does not fire); `either side` fires on a cross in either direction. The dialog echoes the choice in plain words under the select, e.g. "Fires when a 1m close crosses above 64,500.00" |
| Price | Numeric input, prefilled with the active pane's last close | Finite and > 0; accepts `,` grouping; inline danger icon + "Enter a price greater than 0" |
| Mode | Select: `Once`, `Every crossing` (default `Every crossing`) | `Once` fires at most once, then the rule shows `TRIGGERED` and stops evaluating until re-armed from its panel menu. `Every crossing` stays armed and fires at most once per rule, bar and condition on each bar close where the condition flips from false to true. Dedupe state is persisted, so a restart never re-fires the same rule + bar + condition |
| Note | Single-line text, optional, 200 chars | Counter appears after 150 chars |
| Notify | Toggles: `In-app` (default on), `Desktop` notification (default on), `Sound` (default off) | Desktop toggle disabled with hint when native notifications are unavailable; `Sound` also follows the global toggle in the Alerts panel |
| Webhook | Collapsed `Webhook (optional)` section: `URL` (`http://` or `https://` only), signing secret (write-only password field), `Allow local/private network endpoints` checkbox (default off), `Send test` | URL is validated with the SSRF rule below and re-validated on every attempt; the secret is never shown again after save, is stored via Windows Credential Manager or DPAPI-encrypted local config and is never logged, displayed or echoed. `Send test` is disabled until the URL passes validation and reports an inline result ("Test delivered: HTTP 200 in 240 ms" or the error); the test also appears in History |
| Missed while closed | Select: `Notify once on next launch` (default), `Ignore` | OChart is local-only and evaluates nothing while it is closed. `Notify once`: at next launch, closed bars since the rule's last evaluation are checked against the condition (using cached/refetched history); at most one History entry labelled `Missed while closed` is recorded per rule per offline gap and delivered to the configured channels. `Ignore`: bars closed while OChart was closed are skipped and the rule resumes at the next live bar close |

**Webhook delivery rules (M6 scope, issue #24; AGENTS section 6.3).** The dialog explains these in plain words next to the fields; the engine enforces them on every attempt.

- **Scheme:** `http` and `https` only; any other scheme is rejected inline ("Only http:// and https:// URLs are supported").
- **SSRF-safe validation:** the host is resolved and every resolved address is checked before connecting. Loopback, private, link-local, multicast and unspecified ranges are blocked unless the user explicitly ticks `Allow local/private network endpoints` for this rule (default off, helper text "Only enable for a webhook on your own machine or LAN"). The URL is re-resolved and re-checked on every delivery attempt, and redirects are refused (never followed).
- **Request and signing:** `POST` with a JSON body; signature is HMAC-SHA256 over timestamp + body using the per-rule secret (sent with a timestamp header so the receiver can reject stale deliveries); 10 s timeout; bounded retries with backoff only on transport errors or 5xx responses (4xx responses and validation failures are not retried).
- **Delivery log:** every attempt is recorded (attempt number, time, destination host, HTTP status or error, duration, outcome) and surfaced in the alert's History row with secrets redacted. Secrets never appear in the log, UI after save, diagnostics, logs or exports.

Footer: `Cancel`, `Create alert` (primary; disabled while invalid). Enter in single-line fields submits when valid; Esc cancels and restores focus to the invoking control; if the form differs from its initial values, a confirm dialog asks "Discard alert?" (Cancel is the default focus).

- **Alerts panel** (top bar Alerts button, popover 380 DIP wide, max height 480; delivered by M6, issue #24): header `+ New alert`, global `Sound` toggle and filter (`All` / `Active` / `History`). `ACTIVE` rows show state glyph + text badge (`ARMED`), symbol, condition in words ("Crosses above 64,500.00", "Crosses either side of 3,200.00"), mode (`Once` / `Every crossing`), an enable/disable switch and a `..` menu (Edit, Disable/Enable, Re-arm when `TRIGGERED`, Delete, View on chart). Active rules also draw their level line on matching panes. `HISTORY` rows are trigger events, newest first: glyph + text badge (`TRIGGERED 14:32`, `MISSED WHILE CLOSED`), symbol, condition, trigger price and bar time, channel outcomes (`In-app sent`, `Desktop sent`, `Webhook delivered` / `Webhook failed after 3 attempts`) and an expandable delivery-attempt list (`#1 14:32:01 hook.example.com 200 240 ms delivered`, `#2 ... 503 180 ms retry 1/3 (2 s)`, ...). Deleting a rule asks for confirmation naming the rule; invalid stored alert records are quarantined with a visible warning instead of crashing the panel.
- **Trigger-time behavior.** A triggered alert shows an in-app banner (persistent until dismissed) and, when the window is unfocused and the setting is on, a native Windows notification plus optional sound; activating the notification restores the window and selects the alert's pane. Every state carries a glyph and text (never color alone). Empty state: "No alerts yet" + `Create alert` button. Creating alerts is disabled during replay ("Alerts do not fire in replay"); existing alerts are listed read-only during replay and replay playback never sends live notifications or webhook deliveries.

## 12. About dialog

Modal, 400 DIP wide (`size.dialog.sm`), `elevation.2`. Opened from the app menu.

```text
+--------------------------------------------------------------------+
| About OChart (version, commit and providers illustrative)     [X]  |
+--------------------------------------------------------------------+
| OChart  0.0.2-alpha.1  (placeholder value)                         |
| Native charting workstation for Windows                            |
+--------------------------------------------------------------------+
| Commit 36b7854 (placeholder)  Target x86_64-pc-windows-gnu         |
| License  GNU AGPL-3.0-only (app and non-reusable crates);          |
|          Apache-2.0 for reusable crates.         [Notices...]      |
+--------------------------------------------------------------------+
| Data     Your local instance fetches public venue feeds directly.  |
|          Personal local use only; provider terms apply.            |
|          Providers in use: Binance, Bybit, ... (registered list)   |
+--------------------------------------------------------------------+
| [Copy diagnostics]                                         [Close] |
+--------------------------------------------------------------------+
```

- **Illustrative mock values.** The version `0.0.2-alpha.1`, commit `36b7854` and provider list in the wireframe are placeholders only. The shipped About dialog reads workspace version `0.1.0-beta.1`, target/build information and the registered wave-1 venue adapter notices/terms metadata (see [docs/user-guide.md](../user-guide.md)).
- Shows product name, semantic version from the workspace manifest, commit/target/build date injected at build time, license summary (application and non-reusable crates AGPL-3.0-only; reusable crates Apache-2.0) and a `Notices...` button that switches the dialog body to a scrollable third-party notices view with a Back button.
- Data notice is plain language and always visible: the local instance fetches public venue feeds directly; personal local use only; provider terms apply; OChart does not redistribute market data. "Providers in use" lists the adapters actually registered in this build with their terms class and snapshot date (from the adapter descriptors / `docs/data-sources.md`).
- `Copy diagnostics` copies a plain-text block to the clipboard: app version, commit, target, build date, Windows build, DPI scale, text scale, active theme id, reduced-motion setting, renderer backend name and adapter name. No secrets, tokens, webhook URLs, workspace paths or market data are included. A toast confirms "Diagnostics copied".

## 13. Shared overlay patterns

| Pattern | Container | Rules |
|---|---|---|
| Menu / dropdown | `color.bg.raised`, `radius.md`, `elevation.1`, 1px `border.default`, padding 4 | Rows 28 DIP (icon 16 + label 13 + right shortcut hint muted); hover `bg.hover`; checkable items show a check glyph + accent; danger items use `color.status.danger` text + warn icon; Up/Down + Enter + Esc; submenus open 4 DIP to the right at the parent row top |
| Context menu | Same as menu | Opens at pointer (clamped to window); `Shift+F10`/menu key opens at the focused widget; first item focused |
| Tooltip | `color.bg.raised`, `radius.md`, 1px `color.border.strong`, 12 DIP text, max width 280, padding 8x6 | 400 ms hover/focus dwell; hidden on scroll/press/Esc; never contains interactive content; UIA `ToolTip`; suppressed when its text duplicates the accessible name of a simple text button |
| Toast | `color.bg.raised`, `radius.md`, `elevation.1`, 360 wide, bottom-right 12 above status strip, max 3 stacked | 3 DIP left state bar + icon + 13 DIP text + optional single action (e.g. Undo); critical errors are never toast-only - they also appear in a dialog or persistent banner; timer pauses on hover/focus |
| Inline banner | Panel width, 14% status tint, 3 DIP left bar, icon + text + optional action | Used for recovery notices, offline chart cache, validation summaries, import errors; not dismissible when it describes a continuing condition |
| Confirmation dialog | `size.dialog.lg` if long copy, else `md`, `elevation.2` | Title states the action as a question; body names the exact object and consequence; Cancel is default focus and left; primary action repeats the verb ("Remove pane", "Stop import") and uses danger style when destructive |
| Empty state | Centered in its container | Icon `icon.xl` (muted), 15 DIP title, 12 DIP hint, one primary action at most |
