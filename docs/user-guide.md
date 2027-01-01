# OChart user guide

> **Status (2026-12-26, final merged M0-M8 tree; workspace version `0.1.0-beta.1`, no tag or
> GitHub release published yet):** this guide describes the native app after **Phase B2**
> (issue #23 part 2b, PRs #49/#50) on top of the merged engine, data, indicator, storage, alert,
> replay, net and adapter crates. **Implemented and usable in this build:** the native
> Windows window and Direct3D 11 shell; the offline demo workspace and chart; watchlist;
> 1/2/4-pane layouts; timeframes; **studies** (add/remove/reorder any of the nine built-ins on
> the active pane, descriptor-driven settings editor, overlay and own-pane plots,
> crosshair-aware legend, background computation, optional deterministic compute swarm with
> diagnostics and a swarm vs single comparison); **drawings** (all thirteen tools plus Select:
> Trend line, Ray, Horizontal/Vertical line, Rectangle, Circle, Path, Brush, Fibonacci, Text,
> Measure, Long position and Short position; data-space anchors persisted per symbol in the
> workspace, restyle properties dialog for colour/opacity/width/line style plus per-drawing
> lock/hide and text, draggable floating favourites toolbar, move/resize handles, Ctrl multi-select,
> multi-drag, duplicate, copy/cut/paste, lock/unlock, hide/show, z-order, text editing, Ctrl-held
> OHLC snapping (create, resize, body move, crosshair; release returns to free movement
> immediately) plus persistent magnet snapping, Shift 45° constraint, measure stats, Fibonacci
> levels, 100+ step undo/redo);
> **alerts** (rule editor with series picker, level, direction, once/every, missed-bar policy,
> sound toggle, masked optional webhook URL + DPAPI-encrypted signing secret stored only under
> `secrets/<id>.bin`; closed-bar-only evaluation across loaded panes; persisted dedupe state in
> `workspace/alert-state.json` surviving restarts; Once exhaustion with Re-arm; redacted History
> with webhook delivery attempts; session-only notification center, toast, native notification
> and optional beep; alert level lines on charts; replay uses an ephemeral alert preview
> sandbox only); **replay** (start at first/last bar, a date, Unix ms or bar number; play/pause,
> step forward/back, 1x/2x/5x/10x/50x speeds, jump-to-date, buffering indicator, auto-pause at
> end, explicit `REPLAY` chrome on the replayed pane only; charts, studies and sandbox alerts
> only ever see bars up to the cursor; the replayed pane's source is locked until exit; live
> updates buffer separately and apply on exit); **live feeds**
> (DEMO plus the seven wave-1 keyless venues - Binance, Bybit, OKX, Coinbase, Kraken,
> Hyperliquid, Deribit - with canonical symbols, background history fetch, WebSocket forming and
> closed updates validated through `ochart-data`'s `SeriesStore` and coalesced once per frame,
> automatic reconnect with capped exponential backoff that keeps retrying while the pane is
> active plus retrying gap backfill, and explicit per-pane `DEMO`/`CONNECTING`/`LIVE`/`RECONNECTING`/`STALE`/
> `DELAYED`/`OFFLINE`/`ERROR` states, header **Retry** for `OFFLINE`/`ERROR` panes
> (and same-source re-selection retries), with attribution/terms/rate-limit metadata in the
> venue picker and About); **imports** (CSV/JSON dialog with optional column mapping, timestamp-unit
> override, duplicate policy, first-valid-rows preview and validation report, saved `.ochb`
> datasets, opening a dataset in the active pane as an explicit offline `DATASET` source);
> **exports** (PNG of the active pane at 1x/2x with or without drawings via the WIC
> `ImageCodec`, CSV of bars + study values, workspace JSON export and Replace/Merge import with
> a confirmation modal); **Windows UI Automation** for the shell semantics tree (roles, names,
> values, bounds, states, Invoke/Toggle/Select/SetValue/Focus dispatch); background
> persistence/autosave on a worker thread; hidden-pane persistence; lossless high-contrast theme
> round trip; local-only crash/error logs; Settings; command palette; About; headless tests, CPU
> goldens and `ochart --smoke`. **Still open:** keyboard chart crosshair navigation, an in-app
> shortcuts screen, arbitrary saved
> layouts beyond the four presets and a manual 1-hour live soak; the M8/M9 manual checks (clean
> Windows 10/11 VMs, multi-vendor GPU/DPI matrix, Narrator/Accessibility Insights pass, public
> beta) are still open ([docs/testing.md](testing.md)).
> The implemented keyboard map lives in [docs/shortcuts.md](shortcuts.md).
>
> OChart is a local-first native charting workstation for Windows 10 and Windows 11 (x64). It
> needs no account, no server, no browser engine and no API key. It is not affiliated with
> TradingView. Nothing in OChart is investment advice.

## 1. Installing and running

### Installer

`ochart-<version>-windows-x64-setup.exe` installs OChart **per user** without administrator
rights:

- Default install folder: `%LOCALAPPDATA%\Programs\OChart`.
- A Start Menu shortcut is created under **OChart** (`OChart`), with a registered uninstaller
  and an optional desktop icon (unchecked by default).
- The installer bundles `ochart.exe`, `README.md`, `CHANGELOG.md`, `LICENSE.txt`,
  `LICENSE-APACHE.txt` and `THIRD-PARTY-NOTICES.md`.
- **Upgrading:** install a newer setup over the old one; the installer reuses the same
  application id and replaces the program files. Your data is kept.
- **Uninstalling:** use Windows Settings > Apps > OChart (or the Start Menu uninstaller). Program
  files are removed. Your data lives in `%LOCALAPPDATA%\OChart` and is **kept by default**: the
  interactive uninstaller asks whether to also delete it (default **No**); silent uninstall
  (`unins000.exe /SILENT`) never deletes user data.

### Portable zip

`ochart-<version>-windows-x64-portable.zip` extracts to a folder of your choice (including a
USB drive) and runs `ochart.exe` with no installation and no registry changes. Keep the folder
together so the licence and notice files travel with the executable.

### Requirements, files and verification

- Windows 10 (22H2) or Windows 11, x64. Per-monitor DPI v2, Windows 10/11 compatibility and UTF-8
  code page are declared in the embedded manifest. No separate runtime is needed (no .NET,
  WebView2 or Visual C++ redistributable); `ochart.exe` imports only Windows inbox DLLs
  (kernel32, user32, gdi32, d3d11, d3dcompiler_47, dwrite, oleaut32, bcryptprimitives, UCRT).
- Verify downloads against `SHA256SUMS.txt` (SHA-256 of the zip and the installer):

  ```powershell
  Get-FileHash .\ochart-0.1.0-beta.1-windows-x64-portable.zip -Algorithm SHA256
  Get-Content .\SHA256SUMS.txt
  ```

- Your data is stored per user in `%LOCALAPPDATA%\OChart` (see section 15), separate from the
  program folder. If installed together from source, `ochart --version` prints
  `OChart 0.1.0-beta.1`.

### Command line

| Command | What it does |
|---|---|
| `ochart` (no arguments) | Opens the native Windows window (Win32 window + Direct3D 11 flip-model swap chain, vsync present) and runs the OChart shell against `%LOCALAPPDATA%\OChart`. |
| `ochart --smoke [--frames N] [--screenshot <png>] [--size WxH]` | Opens the real window, waits for the deterministic demo data, renders `N` frames (default 30), optionally saves the last frame as PNG, prints a marker line starting with `OCHART_SMOKE_OK frames=30 size=1440x900 ...` and exits 0. Used by the packaging smoke test. |
| `ochart --version` | Prints `OChart <version>` (`0.1.0-beta.1`). |
| `ochart --help` | Prints usage for the GUI, smoke mode, `fetch`, `spike-a` and `--bench-app`. |
| `ochart fetch [OPTIONS]` | M0 placeholder fetcher: prints closed demo bars plus one forming row as CSV (`--bars 0` prints only the header). |
| `ochart spike-a [OPTIONS]` | M0 100k-candle Direct3D 11 feasibility renderer (kept intact; `--benchmark`, `--simulate-device-loss-at`). |
| `ochart --bench-app [--bars N] [--panes 1\|4] [--frames N] [--size WxH] [--vsync] [--screenshot <png>]` | App-level release benchmark: real window + Direct3D 11 + full `App` with deterministic demo bars (default 100,000 single pane + 3 overlay studies, or 4 panes x 10,000), a fixed pan/zoom sequence and a timing/memory report (`OCHART_BENCH_APP_OK ...`; see [docs/benchmarks.md](benchmarks.md)). |

**Console behavior (release builds):** release `ochart.exe` is a Windows GUI-subsystem
executable, so launching it with no arguments (double-click, Start menu, PowerShell) never
opens a black console window. Any command-line mode (`--version`, `--help`, `--smoke`,
`--bench-app`, `fetch`, `spike-a`) attaches to the parent PowerShell/cmd
console before printing, and falls back to opening `CONOUT$`/`CONIN$` when no standard handles
were inherited. Output that is redirected to a pipe or file (`ochart.exe --smoke | Out-File
log.txt`, or a test harness capturing stdout) keeps its redirected handles untouched. Debug
builds (`cargo run`, tests) remain console-subsystem executables.

The window runs at per-monitor DPI: layout uses logical DIPs scaled by the window DPI and chart
canvas geometry is physical pixels. Resize, DPI changes, minimize/restore, focus loss and close
are handled; a lost Direct3D device is recovered in place (device recreated and text cache
cleared). `Esc` cancels a pending drawing/palette/dialog and never exits the app; close the
window or use `Alt+F4` to exit (pending changes are flushed to the workspace snapshot on exit
by the persistence worker). The graphics path is `ochart-ui` -> `ochart-render` display-list
interpreter -> `D3d11Backend`; text is measured and painted with DirectWrite when available,
falling back to the deterministic built-in bitmap rasterizer, and the same display list can be
rasterized on the CPU for goldens and headless tests.

## 2. First launch: the demo workspace

On first launch OChart creates a clean workspace store in `%LOCALAPPDATA%\OChart\workspace`
and opens the shell offline (the demo workspace makes **no network connection**; network
access starts only when you select a live venue or save a webhook URL) with:

- **Active pane:** `DEMO:BTCUSD 1m` with 20,000 deterministic synthetic closed 1m bars ending
  at 2026-01-01T00:00:00Z (synthetic demo data, not market data; the demo feed publishes closed
  history only). Panes load on the named background worker `ochart-data`; the pane body shows a
  loading state until history arrives, then candles with volume lane, major/minor grid,
  price/time axes, last-price line and tag, and crosshair. Wheel zoom and drag pan explore the
  history.
- **Shell layout:** **top toolbar** across the top, **left drawing toolbar** on the far left,
  the **chart column** in the centre (engine **right price scale**, **bottom time scale**,
  last-price tag with candle-close countdown) and the **watchlist** on the right (`Ctrl+B`
  hides it and the chart column expands into the freed width).
- **Watchlist** on the right: `BTCUSD`, `ETHUSD`, `SOLUSD` with synthetic last price and signed
  percent change sampled from the same deterministic demo series a pane loads (so the quote
  matches the pane's last close). The list is virtualized (visible rows plus four overscan rows;
  28 DIP rows).
- **Layout:** single pane. The **Layout** menu or `Ctrl+Shift+1..4` switches between single, 2
  vertical, 2 horizontal and the 4-pane grid; other panes default to ETHUSD, SOLUSD and XRPUSD
  1m. Each pane has its own engine chart and an active-pane highlight. All four pane slots keep
  their own settings even while hidden by a smaller layout.
- **Theme:** dark by default; light and high-contrast dark are available.
- **Status strip:** feed state chip (glyph + explicit uppercase label + colour), active
  venue/symbol/timeframe, study count (when the active pane has studies), display timezone
  selector, data delay/last-bar text, wall clock in the display timezone, `Swarm: on/off`,
  autosave state, background job count, and a `Recovered` button when a recovery notice is
  active.

A clean open shows no recovery notice. Everything in the demo path works offline.

## 3. Shell tour

![OChart desktop shell (dark theme, demo workspace)](images/app-shell-dark.png)

*CPU golden of the desktop shell at 1440x900 (dark theme, demo workspace): top bar with venue/symbol/timeframe pickers and the Chart settings button, left drawing toolbar, centre chart pane with the right price scale, bottom time scale and last-price countdown `01:00`, right watchlist, status strip with OHLC + change, and the saved-workspace toast.*

The shell follows a TradingView-style arrangement at every supported window size (geometry
assertions cover 1024x640, 1440x900 and 1280x800 at 125% DPI; the real-window GPU smoke frame in
[README](../README.md) was captured at 1440x900 physical on a 125%-DPI desktop): **top
toolbar** across the top, **left drawing toolbar** on the far left, **chart column** in the
centre with the engine's **right price scale** and **bottom time scale**, and the **watchlist**
on the right when shown. Narrow windows compact the toolbar control widths and the status strip
(secondary items such as the delay text and swarm label collapse) so nothing overlaps or clips
at 1024x640.

![Compact OChart shell at 1024x640](images/layout-1024x640.png)

*Compact layout at 1024x640 (CPU golden, `layout_1024x640`): compact top-bar control widths, left drawing toolbar, chart column with countdown, right watchlist and a trimmed status strip that keeps the OHLC + change readout and every control inside the window.*

### Top bar

- **OChart** brand, single **ticker button** (`VENUE: SYMBOL`, opens the centred multi-source
  symbol search) and **Timeframe** button showing the active pane's interval (opens the grouped
  interval dropdown with custom entry and Edit list favourites described in section 4). The
  ticker tooltip explains how to change the symbol and source.
- **Indicator** menu: lists the nine built-in studies with their placement (Overlay / Own pane);
  choosing one adds it to the active pane immediately.
- **Layout** menu: single, 2 vertical, 2 horizontal, 4 grid with checkmarks and shortcut hints.
- Icon buttons (with tooltips and accessible names): **Replay** (opens the replay start dialog,
  or toggles play/pause while replay is active), **Alerts** (opens the Alerts dialog on the
  Rules tab; its tooltip shows the rule count), **Notification center** (opens the Alerts dialog
  on the Notifications tab; tooltip shows the unread count), **Studies** (opens the Studies
  panel), **Export and import** (opens the Export and import dialog), **Chart settings** (opens
  the Chart settings dialog), **Command palette** (`Ctrl+K`) and **Settings** (`Ctrl+,`).
  The search/venue/symbol/timeframe widths shrink on narrow windows so every toolbar control
  (including the Chart settings button) stays inside 1024 px without overlap; at 1440 px the full
  widths are used.

### Watchlist (right side)

Shown on the right side of the chart column by default; `Ctrl+B` hides it and the chart column
expands into the freed width (the drawing toolbar stays on the left).

- Header shows the symbol count; candidate dropdown with **Add** and a **Remove** icon button
  (enabled when the active symbol is listed).
- Clicking a row opens that demo symbol in the active pane and loads its history on the worker.
  Rows show symbol, synthetic last price and signed percent change.
- Remove shows a toast with **Undo**; adding and removing are undoable.
- An empty watchlist shows an empty state. Toggle the column with `Ctrl+B`.

### Chart panes

Each pane renders the engine display list: candles, volume lane, grid, price and time axes,
last-price line and tag, study overlays/own-pane sub-plots, drawings, alert level lines,
crosshair and selection handles. The pane header shows symbol, venue + timeframe, the OHLC +
percent readout for the hovered bar (or the latest bar over extrapolated empty slots and when
the pointer leaves the chart or window), and the feed state chip: live-venue panes
always show their own chip (`CONNECTING`, `LIVE`, `RECONNECTING`, `STALE`, `DELAYED`,
`OFFLINE` or `ERROR`), demo/dataset panes show the status-strip state when it is not `LIVE`
(for example `OFFLINE` for a dataset or `REPLAY` on the replayed pane). The chart body also shows
a crosshair-aware **study legend** (top-left): one line per study with its plot values at the
hovered bar (or the latest bar over extrapolated empty slots and when the pointer leaves the
chart or window), `--` during warmup/NaN, `calculating...` while computing and `error` if a
study failed - stale values are never shown.

Pane states are explicit: **Loading** ("Loading history..." or "Loading dataset 'name'..."),
**Loaded**, **Error** ("Couldn't load <symbol>" + reason + **Retry**) and **Empty** ("No bars
for this range" + **Retry**). A dataset pane shows its source as `DATASET <name>` and the
status strip chip shows `OFFLINE` (local cached bars, never live).

Interactions: pointer move shows the crosshair; its vertical dashed line and time-axis tag
snap to the centre of the nearest bar slot - including the empty slots to the right of the
last candle, whose time label is extrapolated from the bar spacing and whose left-edge clamp
is slot 0 - while the horizontal line follows the cursor freely. Hold `Ctrl` while hovering to
snap the crosshair price (and price-axis tag) to the nearest OHLC of the bar under the pointer;
empty slots have no candle and stay free even with `Ctrl`; releasing `Ctrl` returns to the free
price immediately at the same pixel. The pane header OHLC readout, bottom status OHLC/change
and study legend follow the hovered bar while over existing bars and return to the latest bar
while over empty slots or when the pointer leaves the chart, leaves the window or the window
loses focus. Wheel zooms time; `Ctrl`+wheel zooms the price axis; left-drag on empty plot pans
with the Select tool; clicking a pane header or body activates it. Hold `Ctrl` while placing
drawing points or dragging a drawing to snap the active point to the nearest OHLC of the bar
under the pointer; releasing `Ctrl` returns to free movement immediately at the same pixel.
`Ctrl+=` / `Ctrl+-` zoom and `Ctrl+0` resets the active pane. The chart canvas
itself is not a UI Automation element in this build; the shell semantics tree (top bar, venue
and symbol dropdowns, watchlist rows, left drawing toolbar, status strip, dialogs, alerts tabs
and rule controls) is projected to Windows UI Automation by the app window loop (see
[docs/uia.md](uia.md)).

### Left drawing toolbar

The drawing toolbar is the leftmost column of the shell (to the left of the chart column and
watchlist).

- **TOOL** code (`SEL`, `TL`, `RAY`, `HL`, `VL`, `BOX`, `FIB`, `TXT`, `MEA`, `CIR`,
  `PATH`, `BRU`, `LONG`, `SHRT`) and fourteen tool buttons: **Select** plus the thirteen
  drawing tools **Trend line**, **Ray**, **Horizontal line**, **Vertical line**, **Rectangle**,
  **Circle**, **Path**, **Brush**, **Fibonacci**, **Text**, **Measure**, **Long position** and
  **Short position**. Every button has a tooltip with its usage hint and exposes its label to
  UI Automation. On windows shorter than 760 logical pixels the rail widens and lays the tools
  out in two columns so every tool and control stays visible; if even that overflows, the rail
  scrolls with the mouse wheel.
- **MAG** toggle (persistent always-snap magnet: drawing anchors and the crosshair snap to the
  nearest bar OHLC with or without `Ctrl`; default off, where movement is free and holding
  `Ctrl` snaps). **HIDE** and **LOCK** toggles act on the focused drawing(s) when the active
  pane has a selection, and on every drawing in every pane when nothing is selected; the HIDE
  toggle keeps the hidden selection so clicking it again restores the same drawings. **Undo**,
  **Redo** and **Delete** (removes the selected drawing(s)).
- **Floating favourites toolbar:** a compact draggable strip floats over the top-left of the
  active chart with a drag handle (grip) and one icon button per favourite tool (defaults:
  Trendline, Horizontal line, Fibonacci, Rectangle, Brush, Text, Measure). Clicking a favourite
  arms that tool for the chart; the active tool button is highlighted with the accent tint and
  tooltips name the tool, hint and "(active)". Drag the grip to move the strip anywhere inside
  the active chart area - it is clamped to the chart bounds and never lets clicks, drags,
  right-clicks or the wheel outside its own rectangle be swallowed (a chart drag started
  outside always finishes normally even if released over the strip); chart input inside its
  bounds is consumed. Its position and favourite list persist in `app-prefs.conf`
  (`drawing_favourites`, `drawing_toolbar_x`, `drawing_toolbar_y`). Press `F4` (or palette
  **Drawing: toggle favourite tool**, command `drawing.toggle_favourite`) with a drawing tool
  armed to add or remove it from the strip.

### Bottom status strip

- **Feed chip:** six explicit states (`LIVE`, `RECONNECTING`, `STALE`, `DELAYED`, `OFFLINE`,
  `REPLAY`), each with a distinct glyph, label, colour and description, reflecting the active
  pane's feed state. The demo feed reports `LIVE`; a local dataset pane reports `OFFLINE`; a
  live venue pane reports `RECONNECTING`/`STALE`/`DELAYED`/`OFFLINE` from its own state
  machine; replay forces `REPLAY` (with the cursor bar time in the delay slot) until it exits.
  Degraded states are never shown as `LIVE`.
- Active pane `VENUE SYMBOL TF` (or `DATASET name 1m`), study count, timezone dropdown (bundled
  IANA zones; view-only - stored timestamps always stay UTC epoch milliseconds), delay/last-bar
  text, clock, **OHLC + change** readout, `Swarm: on/off`, autosave state (`Autosave: Saved` /
  `Saving...` / `Failed`), background job count and the `Recovered` button when a notice is
  active.
- **OHLC + change** (on by default; toggle in Chart settings): shows the active pane's hovered
  crosshair bar, or its latest bar (including the forming bar) when the pointer is over an
  extrapolated empty slot, away from the chart, outside the window or when the window loses
  focus, as `O 100.00 H 101.00 L 99.00 C 100.50 +0.50 (+0.50%)` using the pane's display
  decimals. The
  absolute change and percent always carry an explicit `+` or `-` sign so direction never relies
  on colour alone. During replay it reads the cursor bar instead of the latest bar.
- On windows narrower than 1180 logical pixels the strip hides the delay text, studies count
  and swarm label and shortens the autosave caption (`Saved` / `Saving...` / `Failed`) so the
  OHLC readout and every control fit without overlap (verified at 1024x640).
- The strip is 32 DIP tall (design token 24) so the 28 DIP dropdown is not clipped.

### Candle-close countdown

Every chart with a loaded series shows the time remaining until the current candle closes as a
small label directly beneath the last-price tag on the right price scale (it flips above the tag
when the last price is near the bottom edge and is skipped only when the pane is too short).
Formats fit the axis on every timeframe: `MM:SS` under one hour (`00:55`), `HH:MM:SS` from one
hour up to a day (`01:27:55`), and `Xd HH:MM` from one day up (`6d 09:27` for weekly candles;
weeks are UTC epoch-aligned, starting Thursday 00:00 UTC). The countdown is rounded up to the
next whole second so a forming candle never shows `00:00`; at the bucket boundary it rolls over
to the next candle's duration.

- **Clock source:** the countdown always uses the data source's clock, never a bare PC clock for
  live venues. **Live venue panes** sample the venue's public server-time endpoint through the
  adapter's source-clock helper on a background worker thread (`ochart-clock-<venue>`, checked
  by the blocking-work probe): Binance `/api/v3/time`, Bybit `/v5/market/time`, OKX
  `/api/v5/public/time`, Coinbase `/api/v3/brokerage/time`, Kraken `/0/public/Time`, Deribit
  `/api/v2/public/get_time`, and Hyperliquid `POST /info {"type":"time"}` (its HTTP 422 falls
  back to the HTTP `Date` header, whole-second resolution). The worker records
  `offset = server_time - local_midpoint` (half the request round trip compensated) per venue;
  the pane's source clock is `app tick clock + offset`. Offsets refresh every 60 seconds; a
  failed sample keeps the last known offset (or 0 = local clock fallback) and retries after
  15 seconds. Selecting a venue, reconnecting or retrying schedules a sample when due.
- **Demo panes** use a deterministic synthetic clock anchored at the configured demo data end
  time plus elapsed app time, so the demo countdown ticks with the workspace clock and never
  reads the network or wall clock.
- **Visibility:** the countdown is shown for demo panes and live venue panes whose feed is
  `LIVE`, `DELAYED` or `STALE` (the source clock keeps counting while data is stale or
  delayed), and hidden while a live pane is `CONNECTING`, `RECONNECTING`, `OFFLINE` or
  `ERROR`, for frozen `DATASET` panes, on the replaying pane during replay, when the pane has
  no loaded bars, when **Show countdown** is off, or when **Show last-price line** is off (the
  countdown follows the last-price label visibility).

## 4. Symbols, watchlists and timeframes

- **Symbols:** the demo universe is the eight demo symbols above; each live venue offers its
  full discovered tradable instrument list (5,481 symbols across the seven venues on 2026-12-26:
  Binance 1,200, Bybit 467, OKX 1,260, Coinbase 899, Kraken 1,240, Hyperliquid 177, Deribit 238)
  with the adapter's default symbols (for example Binance `BTCUSDT`, `ETHUSDT`, ...; OKX
  `BTC-USDT`, ...) as the offline fallback while a list is fetched or when discovery fails.
  Picking any listed symbol (for example `PEPEUSDT` on Binance or `PEPE-USD` on Coinbase) opens
  it in the active pane and loads its history on a background worker (demo generator or live
  venue history fetch). Switching venue, symbol, timeframe, layout or watchlist membership is
  undoable (`Ctrl+Z`/`Ctrl+Y`; 200 edits retained) and autosaved. Picking a demo symbol
  (search, symbol dropdown or watchlist row) while a live venue is selected switches the pane
  back to `DEMO`. The watchlist stays demo-only.
- **Symbol search, ranking and catalog status:** typing in **Symbol search** filters the active
  venue's catalog by exact match first, then prefix, then substring (case-insensitive across
  the symbol, display pair and base asset; `/`, `-` and `_` are ignored, so `btc/usdt`,
  `btc-usdt` and `btcusdt` behave the same). `Enter` selects the first ranked match for a
  non-empty query; an empty or whitespace-only query is a no-op that keeps the active symbol,
  and typing a typo returns no matches and leaves the pane unchanged. With an empty search the
  Symbol dropdown shows and selects the active pane symbol even when it falls outside the
  first 30 catalog entries (or is not in the catalog). The Symbol dropdown shows at most 30
  matches plus one status row at the bottom with the catalog source (`live`, `cached` or
  `default`), the total symbol/match count (for example `showing 30 of 120 matches`) and the
  loading or error state; selecting that row retries a failed discovery or forces a refresh.
  Live venues fetch their instrument list on a background worker (`ochart-symbols-<venue>`),
  cache it in `workspace\symbols-<venue>.cache` and reuse the cache for 24 hours
  (stale-while-revalidate: stale symbols stay searchable while a refresh runs in the
  background). If discovery fails, the cached/default symbols remain usable and the error text
  appears in the status row and Symbol tooltip; the pane's live feed is unaffected.
- **Centred symbol search popup:** click a pane header's **symbol button** (the ticker is now
  a focusable button, visually a flat label), press `Ctrl+Shift+S`, choose the palette command
  **Search symbol...**, or simply type a printable character while the chart is focused (the
  first character seeds the query). A large centred modal opens with the query field focused at
  the top, followed by **Source** (`All sources` or any of the seven live venues) and
  **Market type** (`All types`, `Spot`, `Perp`, `Future`) dropdowns. Rows come from every
  cached source combined: each row shows the ticker in bold, its description (for example
  `BTC / USDT` or `BTC Perpetual`), a market-type badge, and the source name with OChart's own
  vector source badge on the right. The same ticker from different sources is a separate row
  (`BINANCE:BTCUSDT` and `BYBIT:BTCUSDT`), and the result list is virtualized with no 30-row
  cap. Exact ticker matches (separators ignored) rank first across all sources, then prefix
  matches, then substring matches over ticker, description, display pair and base asset; ties
  order by ticker length, ticker alphabetically and venue code. An empty query lists the full
  catalog allowed by the filters. `Up`/`Down`/`PageUp`/`PageDown` move the selection
  (clamped), hovering a row selects it, clicking loads it, and the mouse wheel scrolls the list.
  `Enter` or a click loads the selected row's exact venue and ticker into the active pane as
  one undoable edit (one reset, one history request); `Esc` closes the popup immediately
  (even after typing) and restores focus. DEMO and imported datasets are not listed.
  On startup the app prewarms every live venue catalog in the background (at most three
  workers at a time); fresh caches are reused without contacting the venue, stale caches are
  refreshed stale-while-revalidate, and failed venues wait for an explicit retry (selecting the
  venue, opening the picker status row, or picking a symbol from search).
- **Timeframes and the grouped interval menu:** click the top-bar interval button to open a
  TradingView-style dropdown with the textbox **"Search or add: 5m, 2h, 1D"**, an **Edit list**
  toggle, and six grouped sections: **SECONDS** (`1s, 5s, 10s, 15s, 30s, 45s`), **MINUTES**
  (`1m, 2m, 3m, 5m, 10m, 15m, 30m, 45m`), **HOURS** (`1h, 2h, 3h, 4h`), **DAYS**
  (`1D, 1W, 1M, 3M, 6M, 12M`), **TICKS** (`1T, 10T, 100T, 1000T`) and **RANGES**
  (`1R, 10R, 100R, 1000R`). The compact menu also shows a **FAVOURITES** section (defaults
  `1m, 5m, 15m, 1h, 4h, 1D, 1W, 1M`) and a check mark on the active interval. **Edit list**
  shows checkboxes (which grouped presets appear in the compact menu) and star buttons
  (favourites); both are persisted in `app-prefs.conf` across restarts. Unavailable intervals
  are dimmed with an inline capability note and tooltip explanation rather than silently
  ignored. Stored timestamps remain UTC epoch milliseconds; the demo feed serves closed history
  only; live venue panes also render the venue's provisional forming bar until the closed bar
  finalizes it exactly once.
- **Custom interval entry:** the search textbox accepts arbitrary validated `<N>s`, `<N>m`,
  `<N>h`, `<N>D`, `<N>W`, `<N>M`, `<N>T` and `<N>R` intervals (bounds: seconds 1-86400, minutes
  1-10000, hours 1-2400, days 1-36500, weeks 1-5214, calendar months 1-120, ticks and ranges
  1-1000000), plus bare integer minutes (`5` = `5m`). Press **Enter** to apply; invalid or
  unsupported text shows an inline error and leaves the timeframe unchanged. Typing a number or
  `,` on the chart opens this entry box seeded with the typed digits (TradingView's number-key /
  Comma interval shortcut).
- **Trade-derived intervals (seconds, ticks, ranges):** second candles, tick bars and range bars
  are built strictly from the venue's raw trade feed (`ochart-data` tick/range builders and
  OChart's second-candle builder), never synthesized or interpolated from candles. A tick bar
  closes on its Nth trade (open = first trade price, high/low = extremes, close = Nth trade
  price, volume = summed quantity); a range bar closes when price moves `N` minimum ticks from
  the bar's reference (first trade price); a second candle buckets trades into UTC epoch second
  slots. Range bars infer the symbol's minimum price increment from distinct observed trade
  prices and wait for trades when no increment can be observed — no synthetic tick size or bars
  are invented. Second/tick/range entries are **disabled (dimmed)** on DEMO and DATASET panes
  and for any source without a public trade feed, with an explicit capability note. Switching
  from a trade-derived pane to a source without a trade feed falls back to `1m`.
  - The pane header shows a compact caption such as `Tick 3/10 · 2026-01-01 00:09 UTC` or
    `Range 4 trades / 10R · 2026-01-01 00:09 UTC` (forming progress and the UTC time loaded
    history begins); its tooltip carries the honest history note. A dashed vertical boundary with
    a **History begins** tag marks where loaded trade history starts (at the first loaded trade /
    oldest loaded bar), so limited or live-only coverage is never disguised as full history.
  - A live venue pane loads a recent-trade snapshot first (up to the venue cap: 1,000 trades
    for Binance/Bybit/Kraken/Deribit, 500 for OKX, 100 for Coinbase's public market ticker) and
    then builds bars live from the
    venue's trade stream. Binance history uses aggregate-trade ids (`a:<id>`) and live streams
    use trade ids (`t:<id>`); every trade is deduplicated by id **and** exact
    `(time, price, quantity, side)` fingerprint, so identical fills are counted once across the
    snapshot, live stream and reconnect refill (a multi-fill aggregate row can still differ from
    individual live fills at the boundary). After any trade reconnect, live trades are buffered
    while the trade-history gap refill is in flight and then merged with the refetched trades in
    chronological order. Binance and Deribit accept an end-time cursor, so panning/zooming to
    the left edge pages older trade bars in. Bybit, OKX and Kraken expose only recent trades and
    Coinbase's public market ticker caps snapshots at 100 trades; OChart stops pagination with a
    note instead of guessing. Hyperliquid has no public REST trade history: its bars start from
    the first live trade, and trades missed while disconnected cannot be backfilled (the pane
    says so explicitly after a reconnect).
  - Tick and range bars close on trade activity, not elapsed time, so the candle-close countdown
    is hidden for those panes; second candles keep their normal countdown. The time axis still
    shows UTC times for each bar open; crosshair, drawings and alerts evaluate closed bars like
    any other closed bars (alerts treat consecutive tick/range bars as adjacent). Cached history
    reloads instantly on revisits like time-frame bars.
- **Venues:** the **Venue** dropdown selects `DEMO` (default, no network) or any of the seven
  wave-1 keyless venues: **BINANCE**, **BYBIT**, **OKX**, **COINBASE**, **KRAKEN**,
  **HYPERLIQUID**, **DERIBIT**. Switching venue keeps the current symbol when it is in the
  destination venue's discovered/cached catalog (or its canonical defaults); otherwise it picks
  that venue's first canonical default, fetches history on a background worker and opens a live
  WebSocket stream. A timeframe a venue does not support is refused with a notice.
  About lists each venue's terms class, terms snapshot date, attribution, rate-limit metadata
  and docs URL; the Venue dropdown tooltip shows the same for the active venue. See section 10,
  [docs/adapters.md](adapters.md) and [docs/data-sources.md](data-sources.md).

## 5. Navigating charts

- **Mouse:** pointer move shows the crosshair, axis tags and updates the pane header OHLC
  readout, bottom status OHLC/change and study legend. The vertical line and time-axis label
  snap to the nearest bar centre (clamped to slot 0 on the left, and extrapolated across the
  empty slots to the right of the last candle using the bar spacing); the horizontal line and
  price-axis tag follow the cursor freely and show a `+` prefix while free. Hold `Ctrl` to snap
  the price to the nearest OHLC of the bar under the pointer (empty slots stay free; releasing
  `Ctrl` reverts immediately without moving the mouse). Over empty slots the header/status
  readouts and study legend return to the latest bar; after the pointer leaves the chart or
  window, or the window loses focus, the crosshair and its axis tags clear and the readouts
  return to the latest bar. Wheel zooms time around the cursor; `Ctrl`+wheel zooms that pane's
  price axis around the cursor price (switching auto-scale off); `Shift`+wheel pans horizontally;
  left-drag on empty plot pans 1:1 with pointer capture outside the chart.
- **Axes:** drag the bottom time axis to stretch/compress the time scale without panning (the
  `<`, `>`, `-`, `+` and `Reset` controls appear at the axis's right end; `<`/`>` scroll 10 bars
  older/newer); double-click the time axis to fit all bars. Drag the right price axis to
  stretch/compress that pane's price scale and turn `Auto` off (other panes stay independent);
  double-click it to re-enable auto-fit. Small `A` (auto-scale) and `L` (logarithmic) badges at
  the bottom of each price axis show the active state (filled) and toggle those modes on click.
  Right-click the price axis for **Auto**, **Lock price to bar ratio** (freezes the manual price
  range and scales it with bar width), **Invert scale** (`Alt+I`), **Regular**, **Percent**
  (`Alt+P`), **Indexed to 100**, **Logarithmic** (`Alt+L`), **Move scale to left** (or back to
  right) and **Labels and lines settings...**.
- **Pane maximize:** double-click empty plot space in Select mode (or press `Alt+Enter`) to make
  that pane the sole visible pane; repeat to restore the previous layout. Double-clicking a
  drawing is left to drawing tools.
- **Keyboard:** `Left`/`Right` move 1 bar; `Ctrl+Left`/`Right` move 10 bars;
  `Ctrl+Up`/`Down` zoom in/out; `Alt+Shift+Left`/`Right` or `Home`/`End` jump to the first/last
  bar; `Alt+R` or `Ctrl+0` resets the whole view; `Alt+L` toggles logarithmic scale; `Alt+I`
  inverts the price scale; `Alt+D` toggles the Object tree / Data window panel; `Alt+Enter`
  maximizes/restores the active pane; plain letter keys open symbol search (auto-scale uses the
  `A` badge, price-axis double-click or the Auto menu item); `Esc` cancels a pending drawing
  preview.
  While a drawing is selected, arrow keys are reserved for drawing nudge.
- The engine supports linear, logarithmic, percent and indexed price labels, inverted mapping,
  auto-fit and manual price zoom; candles never rely on colour alone (hollow up candles, solid
  down candles, doji ticks).
## 6. Layouts and panes

![Four-pane OChart layout](images/layout-four-panes.png)

*Four-pane layout (CPU golden): each pane keeps its own symbol, timeframe, studies and drawings; the active pane drives the top bar and status strip.*

- Four presets: single pane, 2 vertical, 2 horizontal and 4 grid, from the **Layout** menu or
  `Ctrl+Shift+1..4`. Multi-pane layouts have draggable splitters; newly visible panes load their
  history on the background worker.
- Each pane keeps its own symbol, timeframe, dataset source, engine chart, studies and drawings
  plus the active-pane highlight; the active pane drives the top-bar controls, left drawing
  toolbar and status strip.
- **All four pane slots persist** (symbol, timeframe, dataset source, studies and drawings),
  including slots hidden by the current layout; they are restored on restart and shown again when
  a larger layout is selected.
- Saved arbitrary layouts with custom names, more than four panes and per-pane study stacks are
  a later follow-up (the workspace schema supports up to 64 layouts of up to 32 panes).

## 7. Studies (indicators)

![SMA overlay and RSI own-pane study with legend](images/studies-legend.png)

*An SMA overlay and RSI own-pane sub-plot with the crosshair-aware study legend (CPU golden).*

The **Indicator** menu, the **Studies** panel (top-bar Studies icon) and the command palette
(`studies.add.<id>`) add any of the nine built-in studies to the active pane; duplicates are
allowed and receive unique instance ids (`SimpleMovingAverage`, `SimpleMovingAverage.2`, ...).
The Studies panel lists each study with placement, status (`ready`, `calculating...`, `error`)
and **Up** / **Down** / **Settings** / **Remove** buttons. Add, remove, reorder and settings
changes are undoable and persisted per pane slot in the workspace document.

| Study | Id | Placement | Plots | Inputs (default, bounds, step) |
|---|---|---|---|---|
| Simple Moving Average | `sma` | Overlay | `sma` | `period` 20 (1..=500, 1) |
| Exponential Moving Average | `ema` | Overlay | `ema` | `period` 20 (1..=500, 1) |
| Volume Weighted Average Price | `vwap` | Overlay | `vwap` | `anchor`: `utc_day` (default) / `continuous` |
| Bollinger Bands | `bollinger` | Overlay | `middle`, `upper`, `lower` | `period` 20 (2..=500, 1), `multiplier` 2.0 (0.1..=10.0, 0.1) |
| Relative Strength Index (Wilder) | `rsi` | Own pane | `rsi` | `period` 14 (1..=200, 1) |
| MACD | `macd` | Own pane | `macd`, `signal`, `histogram` | `fast_period` 12, `slow_period` 26 (slow must be > fast), `signal_period` 9 |
| Average True Range (Wilder) | `atr` | Own pane | `atr` | `period` 14 (1..=200, 1) |
| Stochastic Oscillator (slow) | `stochastic` | Own pane | `k`, `d` | `k_period` 14, `k_smooth` 3, `d_period` 3 |
| Volume | `volume` | Own pane | `volume` (histogram), `volume_ma` (line) | `ma_period` 20 (1..=500, 1) |

- **Settings editor:** descriptor-driven modal with numeric inputs (bounds and step from the
  descriptor), toggles for boolean inputs and dropdowns for choice inputs, plus **Reset to
  defaults**, **Cancel** and **Apply**. The draft is validated continuously; descriptor
  violations (out-of-range, wrong kind, invalid choice, unknown key) and indicator constraints
  (for example MACD `fast_period >= slow_period`) are shown inline as "Invalid settings: ...",
  Apply keeps the dialog open and never changes the study while invalid.
- **Computation:** studies compute on the dedicated `ochart-studies` worker thread via the
  incremental `IndicatorRuntime`, or - when **Run studies with the compute swarm** is enabled in
  Settings (or the toggle in Compute diagnostics) - through `ochart_indicators::ComputeSwarm`
  with the configured worker count (1-16) and work-unit budget. Switching series or timeframe
  or changing settings clears computed values first and marks studies `calculating...`;
  reordering keeps the already computed values (still valid for the same bars and settings) and
  only changes plot order. Toggling the compute swarm immediately re-runs every study on loaded
  panes through the newly selected path (clearing values first), so the status strip never
  labels values computed by the other path. The legend and chart never display stale plots. A
  newer request cancels/supersedes older ones. Studies on a dataset pane compute on that
  dataset's bars.
- **Incremental updates:** appending a newly closed bar to a loaded pane (live venue closed
  updates, buffered replay-exit updates or injected test updates) updates studies through the
  runtime's incremental path; tests assert incremental output equals a full batch (see
  [docs/studies.md](studies.md) and `apps/ochart/tests/live_feed_flows.rs`).
- **Legend:** top-left overlay lines, one per visible study, with plot values at the crosshair
  bar (or the last bar when not hovering), formatted to the pane's price decimals; NaN warmup
  values render as `--`; loading shows `calculating...`, failures show `error`.
- **Compute diagnostics:** opens from the Studies panel **Diagnostics...** button or the palette
  (`app.diagnostics`). It shows the execution mode, the last swarm run (studies, workers,
  budget, elapsed ms, total cost units, fallback-to-single flag, skipped items and the first
  agent log lines with role/agent/task/duration/cost/attempts/outcome) and a **Run comparison**
  button that runs the same active-pane studies through `ComputeSwarm` and
  `ComputeSwarm::run_single` on the study worker, displaying measured elapsed times, cost units
  and whether every study agrees within 1e-9 relative tolerance. If the swarm work budget cannot
  admit a study it reports an error state for that study (with no plots) instead of stale values.
- **Persistence:** studies and scalar settings are stored in the workspace schema (`studies`)
  bound to the pane slot. Unknown indicators, invalid settings or missing panes in a saved or
  imported document are skipped with a visible recovery notice rather than crashing.
- Custom studies compiled against `ochart-sdk` (`IndicatorDefinition`) plug into the same
  runtime/descriptor contracts ([docs/studies.md](studies.md), [docs/sdk/README.md](sdk/README.md)).
  There is no plugin or script loader.

## 8. Drawings

![Fibonacci retracement and measure drawing with selection handles](images/drawings-fib-measure.png)

*Fibonacci retracement levels and a Measure box with stats, drawn on the demo chart (CPU golden).*

The left drawing toolbar (the leftmost shell column) offers Select plus thirteen drawing tools:
**Trend line**, **Ray**, **Horizontal line**, **Vertical line**, **Rectangle**, **Circle**,
**Path**, **Brush**, **Fibonacci retracement** (levels 0, 0.236, 0.382, 0.5, 0.618, 0.786, 1
with price labels), **Text**, **Measure**, **Long position** and **Short position**, plus the
draggable floating favourites strip described in section 3.

- **Create:** choose a tool (rail button, favourite button, palette `tool.<id>`, or `F4` to
  favourite the armed tool), then click one point for horizontal/vertical line and Text, or two
  points for the two-click tools (trend line, ray, rectangle, Circle, Fibonacci, measure, Long
  position, Short position). The Position tools use anchor 0 as the entry and the second click
  as the target/stop level: Long mirrors the target above and stop below the entry (Short the
  reverse) into a symmetric 1:1 reward/risk box with green reward and red risk zones, zone
  labels and a measure-style stats box (price delta/percent, bars, duration, entry). Two-click
  tools arm a pending preview; `Shift` constrains
  trend line/ray angles to 45° steps. Hold `Ctrl` while placing points to snap each point (and
  the live preview) to the nearest open, high, low or close of the candle under the pointer;
  releasing `Ctrl` returns the preview to free movement immediately at the same pixel. Persistent
  magnet snap (toolbar **MAG** or Settings) keeps snapping on with or without `Ctrl`. Text opens a
  text dialog (up to 512 bytes of UTF-8; empty text renders a placeholder). After placing a drawing
  the tool returns to Select; `Esc` cancels a pending preview and returns to Select.
- **Path:** click to add vertices (2 to 64 anchors). Finish with `Enter`, a double-click, or a
  click near the first/last vertex (within the handle hit tolerance); a new vertex is added by
  the first click of a double-click and the second click finishes. `Esc` discards the pending
  path. Every vertex exposes a handle after creation.
- **Brush:** press and drag to draw freehand; anchors are sampled along the pointer path every
  5 pixels (capped at 64) and the stroke is created on release (a plain click without dragging
  creates nothing). The selected Brush exposes only its first and last handles; `Esc` cancels
  a pending stroke.
- **Circle:** two clicks define the bounding rectangle; the ellipse inscribed in it is filled
  with the drawing fill alpha and stroked with the chosen line style. Hit-testing uses the
  ellipse interior/edge and the two opposite-corner handles resize it.
- **Select:** click a drawing (or its handle) with Select; its anchor handles (8×8 squares) are
  drawn. `Ctrl`+click toggles drawings in a multi-selection when the press releases without
  moving past the 3 px click threshold; pressing `Ctrl` at pointer-down and dragging past it
  clones the selected drawing(s) and drags the clones instead. `Ctrl`+drag on a handle of the
  selected drawing always resizes it (no toggle or clone).
- **Move / resize:** drag a drawing body to move it (with several drawings selected, all
  unlocked selected drawings move by the same data-space displacement); drag an anchor handle to
  resize. Press `Ctrl` *mid-drag* (after starting the drag without `Ctrl`) to snap the grabbed
  point to the nearest OHLC of the candle under the pointer (every selected drawing follows by
  the same data-space delta, keeping its shape), or while dragging a handle to snap that anchor
  to the nearest OHLC/bar time. Releasing `Ctrl` mid-drag returns to the free translation from
  the drag-start pixel immediately, without committing or losing the drag. Starting a body drag
  with `Ctrl` already held clones the selected drawing(s) and drags the clones (P2-29). Losing
  window focus counts as releasing `Ctrl`. Each drag or clone is one undo step.
- **Clipboard / duplicate / delete:** `Ctrl+C`, `Ctrl+X`, `Ctrl+V` (paste into the active pane,
  shifted one bar later), `Ctrl+D` duplicate (one bar later, unlocked), `Delete` or `Backspace`
  (when the chart has focus and no text/numeric field is focused), or the toolbar Delete button. Also
  in the palette: copy/cut/paste/duplicate/delete. Deleting removes every drawing in the
  multi-selection as one undo step.
- **Right-click context menu:** right-click a visible, unlocked drawing to select it and open the
  chart context menu with **Properties...** (`F3`), **Lock drawing**/**Unlock drawing**,
  **Hide drawing**, **Delete drawing** and **Remove all drawings**; right-click empty chart
  canvas to open the menu with **Remove all drawings** only (the per-drawing items are disabled
  without a target, and right-clicking a pane without drawings does nothing). `Esc` or a left click away
  closes the menu without beginning a drag or creating a drawing. Right-click also clears focus
  from a text field, and clicking the chart always moves keyboard focus off text fields so
  `Delete`/`Backspace` act on the drawing selection again. While you type in any text or numeric
  field (symbol search, drawing text dialog, alert/study/import/export/settings fields), or while a
  modal, the command palette or a popup is open, `Delete`/`Backspace` never delete drawings.
- **Remove all drawings:** **Remove all drawings** in the chart context menu or palette
  `drawing.delete_all` (**Drawing: remove all on pane**) clears every drawing on the active pane
  (including locked and hidden ones) as a single undoable edit; the toast offers **Undo**, and the
  toolbar **Undo**/**Redo** or `Ctrl+Z`/`Ctrl+Y` restore/reapply the whole set. Other panes are not
  touched.
- **Properties dialog:** `F3`, the palette command `drawing.properties` (**Drawing:
  properties...**) or context-menu **Properties...** opens a modal for the selected drawing:
  colour (hex `#RRGGBB`/`#RRGGBBAA` plus eight one-click preset swatches), opacity 0-100%,
  line width 0.5-8 px, line style (Solid / Dashed / Dotted), per-drawing **Locked** and
  **Visible** toggles, the text content for Text drawings, plus **Delete**, **Cancel** and
  **Apply**. Invalid colour/opacity/width drafts keep the dialog open with an inline error and
  never change the drawing. **Apply** commits every change as one undoable edit; `Enter` in a
  numeric/text field also applies. Opacity multiplies stroke, fill, label, selection and handle
  alpha; line styles render as solid, evenly dashed or dotted segments; the first Escape closes
  the dialog because focus opens on the Locked toggle.
- **Lock / hide:** `Ctrl+L` locks or unlocks the selection (locked drawings render normally but
  ignore hit-testing and cannot be edited); palette `drawing.unlock_all` unlocks the pane.
  `drawing.hide` hides the selected drawings and clears the selection; `drawing.show_all`
  shows them again. The toolbar **HIDE** / **LOCK** toggles act on the focused drawing(s) when
  something is selected (keeping the selection so a second click restores the same drawings)
  and on every drawing in every pane when nothing is selected. Both flags are stored per drawing
  with the rest of its style.
- **Z-order:** `Ctrl+Shift+]` bring to front, `Ctrl+Shift+[` send to back; palette
  `drawing.raise` / `drawing.lower` step one place.
- **Text:** `F2` (or palette `drawing.edit_text`) edits the selected Text drawing; applying is
  an undoable edit.
- **Data space and persistence:** anchors are stored as UTC epoch milliseconds + price (never
  pixels) in `WorkspaceDocument.drawings` bound to the pane slot, layout and the pane's
  `(venue, symbol)` series; drawings survive pan, zoom, scale changes, DPI changes and restart.
  Engine drawings are written with colour (default blue RGBA 59,130,246,255; explicit alpha kept),
  line width, line style (solid/dashed/dotted), opacity (`stroke_alpha`), fill alpha
  (`fill_alpha` and the legacy `fill` RGBA slot for filled shapes), label visibility
  (`show_labels`) and font size (`font_size_px`); prices are rounded to four decimals on save
  so stored JSON floats stay checksum-stable. Legacy records without the newer style fields or
  without `venue`/`symbol` still load: style fields default to solid opaque, unbound records
  belong to whichever series the pane shows, and legacy unbound records keep pre-#68 labels-on
  rendering even though older files stored `show_labels: false` (new bound records round-trip
  the flag).
- **Per-symbol drawings:** each drawing belongs to the symbol (and venue) it was created on.
  Switching symbol/venue/dataset or restoring a different pane configuration saves the pane's
  current drawings into the workspace's inactive store (bound to the old series) and restores
  the drawings bound to the new series (or none). Switching back restores them with their
  styles, lock/hide flags and text; other symbols' drawings survive saving and restart. Timeframe
  changes keep the same symbol's drawings unchanged. Layout switches and layout undo/redo
  rebind inactive drawings to the active layout, and multi-layout documents opened from disk
  rebind their other-layout drawings to the active layout so nothing is stranded and saves stay
  valid; legacy unbound records load into the active series.
- **Deletion persistence:** deleting a drawing, cutting, or removing all drawings is written by
  the normal autosave/snapshot path; after closing (or `Ctrl+S`) and reopening the app the
  deleted drawings stay gone. Undo/redo history is session-only: a fresh launch starts with an
  empty history, so undo/redo can never resurrect a drawing removed before the reload.
- **Validation:** invalid/corrupt saved drawing records (unknown tool, wrong anchor count,
  non-finite price) are skipped on load/import with a visible notice banner, a `Recovered`
  status button and a Details dialog listing each skipped record; valid drawings in the same
  document still load. Undo history covers drawings and studies together (200 steps).
- Drawings belong to the pane slot and symbol they were created on; multi-pane layouts show
  each pane's own drawing set. Path and Brush are capped at 64 anchors (matching the storage
  limit); a Brush hides its interior anchors from the handle set.

## 9. Alerts and webhooks

![New alert rule editor with webhook URL and masked signing-secret field](images/alerts-editor.png)

*The alert rule editor: series picker, level, direction, trigger mode, missed-bar policy, sound, optional webhook URL (shown clear; not a secret) and masked signing-secret field (empty in this capture) (CPU golden).*

The **Alerts** icon (or `Ctrl+Shift+A`, or palette **Alerts...**) opens the **Alerts** dialog
with three tabs; **Notification center** (or the info icon) opens the Notifications tab
directly. Everything works on closed bars only: a provisional forming bar can never trigger a
rule.

### Rules tab

- **New rule** opens the rule editor. Fields:
  - **Series**: picker over the loaded pane series (active pane series is preselected).
  - **Trigger level**: finite price number (defaults to the active pane's last close).
  - **Direction**: `Crosses above`, `Crosses below` or `Crosses either way`. A bar that
    closes exactly at the level is not a cross; starting at the level and closing beyond it is.
  - **Trigger mode**: `Every crossing` or `Once`. A `Once` rule sets an exhausted flag after
    its first trigger; the list then shows **Once triggered - re-arm to use again** and a
    **Re-arm** button (re-arming keeps the baseline and dedupe history).
  - **Missed bars**: `Ignore missed bars` (a gap of more than one timeframe interval skips the
    crossing and logs "Missed bars skipped") or `Evaluate across missed bars` (the last known
    close is compared with the new bar's close across the gap).
  - **Play sound on trigger**: per-rule sound switch. The beep sounds only when this switch
    **and** Settings > **Alert sound** are both on.
  - **Webhook (optional)**: URL (http/https) and signing secret. The secret input is **masked**
    while typing (the field only ever shows `•` mask bullets; the plaintext draft is never
    placed in the text field, semantics/UIA `Value`, display list or `Debug` output - the
    editor draft's `Debug` prints `<redacted>`). The secret is encrypted with Windows DPAPI
    (current user) and written only as a blob under `%LOCALAPPDATA%\OChart\secrets\<id>.bin`;
    it is never stored in the workspace, `alert-state.json` (only the opaque secret id is),
    logs, notifications, toasts or error messages. Editing in the masked field (typing,
    backspace, paste, select-all replace, UIA `SetValue`) updates the real draft; the draft is
    cleared when the editor closes. When editing a rule, leave the secret blank to keep the
    stored one when the rule already references a secret id; the worker checks that the blob
    exists and reports a missing secret as a disabled-webhook error. **Saving is non-blocking:**
    the rule is saved immediately (shown with `Webhook: validating...` for a moment) and the
    full SSRF resolve-then-check validation (DNS), the secret-existence check and any DPAPI
    secret write/removal run on the background `ochart-alert-save` worker - the UI thread never
    touches DNS, DPAPI or files. Only cheap in-memory URL syntax checks happen before saving.
    If validation or the secret check fails, the rule stays saved and active for chart alerts,
    its webhook is disabled (`Webhook disabled: <reason>`), and a warning toast plus
    notification-center entry explain why; the reason never includes the URL path/query or the
    secret. Results from an older save (or for a deleted rule) are ignored. Loopback/private
    targets are accepted only while Settings > **Allow local/private webhook endpoints** is
    on (IP literals are checked immediately; host names by the worker).
- Each rule row has an enable switch, **Edit**, **Delete** and a status line: `Armed - waiting
  for a closed-bar crossing`, `Armed - triggered N time(s)`, `Once triggered - re-arm to use
  again` or `Disabled - baseline stays warm; crossings are logged, not triggered`.
- **Evaluation:** every newly closed live bar of a pane series (live feeds, live demo updates,
  buffered live bars applied on replay exit, or injected test updates) is evaluated against all
  rules for that series in rule order. Rules do not evaluate historical bars on startup (when a
  pane's history loads and *no* rule for its series has a baseline yet, the last closed bar is
  evaluated once purely to warm the baseline; the first closed bar never triggers), so a restart
  never re-fires old bars. Dedupe keys `(rule id, bar open time, condition)` are persisted, so a
  duplicate closed bar after a restart is suppressed (logged as "Duplicate suppressed") and no
  webhook is re-sent. Changing series, level or direction resets the baseline.
- **Replay preview sandbox:** while replay is active, revealed bars are evaluated only in an
  ephemeral sandbox copy of the rules (fresh baselines). The replay bar readout shows
  `alerts preview only` and the Alerts dialog shows a replay notice. Sandbox previews never
  mutate the real engine baselines, dedupe keys, History log or `alert-state.json`, and never
  raise toasts, notifications, beeps or webhook deliveries. On **Exit replay**, live updates
  that arrived while replaying (buffered closed bars) are applied and evaluated normally by the
  production engine.
- **Trigger effects:** an in-app toast with a **View** action, an entry in the notification
  center, a native Windows notification (balloon/toast via `show_notification` on a helper
  thread), the optional beep, and - when a webhook URL is configured - a signed POST queued to
  the background `ochart-alert-webhook` worker. The UI thread never waits on network I/O.
- **Chart level lines:** active-series rules draw a horizontal alert line in the main price pane
  with an `ALERT <rule id> <price>` tag (muted line/tag colour, never the alert colour, when
  disabled). Lines are drawn on every pane whose series matches a rule - including the replaying
  pane (over the revealed slice) and other matching panes while replay runs elsewhere. The line
  is display-only; change the level in the rule editor.

### History tab

![Alerts history with redacted delivery attempts](images/alerts-history.png)

*The History tab records triggered, duplicate-suppressed, disabled and missed bars plus redacted webhook delivery attempts (CPU golden).*

Newest first: timestamp, rule id, series, crossing condition, outcome (`Triggered`,
`Duplicate suppressed`, `Would have triggered (disabled)`, `Missed bars skipped`), bar close
time, price, level and the **redacted** webhook delivery summary, for example
`attempt 1: HTTP 500; attempt 2: delivered (HTTP 200)` or `blocked: ...`. Attempts never
contain the URL, the secret or response bodies; **Clear history** empties the log only.

### Notifications tab (notification center)

![In-app alert notification center](images/notification-center.png)

*The session-only notification center with `Read`/`Unread` markers and `Mark all read` / `Clear` controls (CPU golden).*

Newest first entries with `Read`/`Unread` marker, title, time and message; opening the
Notifications tab marks everything read (the unread count is shown in the top-bar tooltip).
**Mark all read** and **Clear** act on the in-app list only (bounded to 200 entries). The
notification center is **session-only** (in memory): entries are not persisted and are cleared
when OChart exits. The persisted alert audit trail is the **History** tab.

### Webhook delivery

Requests are HTTP/1.1 `POST` with `Content-Type: application/json`, `X-OChart-Timestamp`
(UTC epoch ms) and `X-OChart-Signature: sha256=<lowercase hex HMAC-SHA-256>` over the timestamp
string bytes immediately followed by the raw body. Response: 2xx succeeds; 5xx/transport errors
are retried up to 3 attempts with 500 ms exponential backoff (capped at 8 s); 3xx redirects are
refused; 4xx and SSRF/secret blocks are final. Delivery runs on the background worker and is
recorded back into the History log as it completes. See [docs/alerts.md](alerts.md) for the full
signing and verification reference. Delivery is at-most-once across crashes and bounded-retry
in-process.

## 10. Replay and live feeds

![Replay active with the replay bar and REPLAY chip](images/replay-active.png)

*Replay active: transport bar with play/pause, step, speed and jump controls, `REPLAY` chip on the replayed pane only, and sandboxed alerts (`alerts preview only`).*

### Replay

Click the **Replay** icon (or run **Replay: start or play/pause**) to open **Start replay** for
the active pane:

- **Start at**: `First bar` (first bar as cursor), `Current last bar` (paused at the end) or
  `Date, Unix ms or bar #`. Starting replay requires the active pane to be loaded; if the pane
  is still loading, empty or failed, **Start replay** is refused with an inline error and the
  dialog stays open until the pane has bars.
- The date/bar input accepts `YYYY-MM-DD` (UTC midnight; the first bar at or after that
  instant), values of 10,000,000,000 or more as Unix epoch milliseconds, or smaller integers as
  1-based bar numbers. Out-of-range values are clamped. Invalid text and **impossible calendar
  dates** (for example `2026-02-31`, `2026-02-29` or `2026-04-31`) are rejected with an error;
  leap days such as `2024-02-29` are accepted.

While replay is active a **REPLAY bar** appears above the chart column:

- **Play/Pause** button (or `Space`), **Step back** / **Step forward** buttons (`Left` /
  `Right` arrows reveal/hide one bar), **speed** dropdown `1x`/`2x`/`5x`/`10x`/`50x`
  (`Up`/`Down` arrows step the presets; one bar per second at 1x), a **jump** text input with
  the same formats as above and **Jump**, the readout
  `Bar <revealed> / <total> | <cursor time> | alerts preview only` and **Exit replay**.
  **BUFFERING** appears next to `REPLAY` while the cursor has caught up with the currently
  available bars. Impossible calendar dates in the jump input are rejected with a notice and
  leave the cursor unchanged.
- The scheduler is elapsed-time based: playback reveals bars from wall-clock time, so stalls
  never skip or duplicate a bar, pausing stops immediately, and speed changes reveal due bars
  first and continue from the same cursor. Reaching the last bar auto-pauses.
- The replayed pane's chart and studies only ever see bars `..=cursor`; the cursor bar is
  treated as closed and no forming bar is shown. Studies recompute for the revealed slice and
  never display stale values. Alerts are evaluated only in the ephemeral preview sandbox
  (see section 9): no notifications, beeps, webhooks or saved state changes. The status strip
  shows `REPLAY` with the cursor time; the `REPLAY` chip appears only on the pane actually
  replaying (never on other panes).
- **Source changes are locked while replaying.** While the active pane is the one replaying,
  the **Venue**, **Symbol** and **Timeframe** pickers are disabled, and the equivalent actions
  (venue/symbol/timeframe change, watchlist row selection, opening an imported dataset) are
  refused by the app with an **Exit replay first** notice. **Undo/Redo** and **workspace
  import** end replay cleanly first (restoring the live series and applying any buffered live
  updates), then apply their change. Late history/live results for a replaying pane are dropped,
  so a replaying pane's chart can never receive the full live series mid-replay.
- Live updates for the replayed pane (live feed bars or injected updates) are **buffered**
  separately and never enter the replay view. **Exit replay** restores the full live series,
  applies the buffered closed/forming updates in order (evaluating them with the production
  alert engine), recomputes studies and returns the status strip to the pane's live feed state.
- Drawings stay visible and unchanged during replay and after exit. Replay runs on one pane
  (the active pane at start); selecting another pane during replay is allowed (its source
  pickers remain usable) and the replay bar keeps controlling the original pane.

### Live venue feeds

![Live feed error state with explicit ERROR/OFFLINE chips and Retry](images/live-feed-error-state.png)

*Explicit failure state: a live venue pane whose adapter is unavailable shows `Couldn't load ...` with **Retry** and the status strip reports `OFFLINE` - never `LIVE`.*

Choose a venue in the top bar (or a venue's symbol in the Symbol dropdown) to switch the active
pane from `DEMO` to that venue:

- **History and scroll-left older bars:** the pane shows a loading state while a named worker
  thread (`ochart-live-hist-<pane>`) fetches a small **first batch of 299 recent closed bars**
  (`LIVE_INITIAL_HISTORY_BARS`, capped by the venue's documented depth; 299 closed bars plus
  the forming bucket fit one 300-candle OKX page and sit inside Coinbase's 350-candle page, so
  every venue's first batch is a single REST request) from the venue's public REST endpoint
  and normalizes it through `ochart-data`'s `SeriesStore`, so the first candles paint as soon
  as that single batch arrives. When you pan or zoom the chart so its
  leftmost visible bar reaches the oldest loaded bar, an `ochart-live-older-<pane>` worker
  requests the next **500 older bars** (as-of cutoff = the oldest loaded bar), and they are
  merged ahead of the existing history without duplicates, rewrites or reordering while
  keeping your viewport, right edge and the current forming bar. The pane header shows
  `Loading older...` while a page is in flight; paging stops when the venue returns fewer
  bars or nothing, adds no new bars, or reaches its depth cap (for example Kraken's 720 bars or
  Hyperliquid's 5,000). A failed older-history page shows `older history fetch failed` and backs
  off exponentially (2 s, doubling to 30 s) instead of retrying every frame; the retry succeeds
  normally once the venue recovers. Changing source cancels pagination.
- **Cached history and instant revisits:** the closed history of every live series is cached
  in `workspace\live-cache\live-<hash>.cache` (validated tab-separated text with a versioned
  header, 24 h TTL, at most 48 series, newest 2,000 closed bars per series, 1 MiB per file and
  12 MiB total; written atomically - temp file, `sync_all`, rename - on a background
  `ochart-live-cache` writer thread after fresh history loads, closed bars, gap heals and
  older-history pages, throttled to one save per series every 2 s during live updates; old
  entries are evicted oldest-first and expired entries removed by the writer). Selecting a
  series whose closed history is cached (same session or after a restart) paints the cached
  bars **in the same frame** with the explicit `CONNECTING` chip while the history refresh and
  WebSocket start; cached bars are never shown as `LIVE`. When the refresh lands the fresh
  history replaces the preview and any early socket updates buffered during the refresh are
  applied in order. If the refresh fails the cached bars stay visible with the `OFFLINE` chip,
  the error detail and the header **Retry** button. Entries older than 24 hours are ignored and
  fetched normally. Corrupt, oversized, misnamed or non-UTF-8 cache files are ignored, moved to
  a `.corrupt` file and reported as a visible load warning; hidden leftover temp files from an
  interrupted write are removed on start. The cache directory is separate from the workspace
  store files and never modifies them.
- **Live stream:** the WebSocket worker (`ochart-live-ws-<pane>`, a dedicated I/O thread)
  starts **in parallel with the history fetch** (same cancellation token) and opens the venue's
  public WebSocket candle stream, sends any subscribe frames, decodes each text message with
  the adapter and posts validated bar updates to the UI thread. Both workers share one
  long-lived keep-alive HTTP client and one cached adapter instance per venue, so TLS/keep-alive
  pools and the venue rate-limiter bucket survive across history, older-history, gap and live
  requests. Forming and closed updates that arrive before the history result are buffered per
  pane (bounded; oldest forming updates are dropped first if the bound is ever reached) and
  applied in arrival order once history lands; the latest socket state is tracked so a stale
  pending `LIVE` can never override a later `RECONNECTING`/`CONNECTING` during the refresh.
  Venue pings are answered automatically, and for
  venues that need client keepalive text (Bybit, OKX, Kraken, Hyperliquid, Deribit) the worker
  sends the adapter's keepalive message at the subscription interval whenever the socket has
  been idle; any received traffic resets the timer. Live updates arrive over the WebSocket
  only - the app never REST-polls while a socket is streaming (REST history is used only for
  the initial batch, scroll-left older pages and gap backfill). Every frame drains all queued
  socket messages and applies **one coalesced batch per pane**: closed bars are validated in
  arrival order, appended in place to the pane history and the chart series (no history clone
  or series rebuild), the latest forming bar is committed once, auto price scales refresh once
  and studies are submitted at most once for the batch. Forming updates render as a provisional
  bar by mutating the chart series' forming bar in place (O(1) in the history length); a closed
  update for the same bucket replaces it exactly once, updates the history cache and evaluates
  closed-bar alerts, and the study worker receives only the appended bars (its closed-bar
  mirror is refreshed incrementally instead of cloning the full history on the UI thread);
  duplicate/out-of-order/non-finite updates are rejected by `SeriesStore`. Malformed
  messages are ignored, counted and recorded as the pane's last feed error (visible in the pane
  header tooltip) without breaking the stream.
- **Reconnect, gap healing and Retry:** when the socket drops, the venue closes it or a
  connection attempt fails, the pane switches to `RECONNECTING` immediately (before the
  backoff wait) and the thread keeps retrying while the pane is active with capped
  exponential backoff (base 250 ms, cap 5 s), re-sending the subscription each time. There is
  no permanent five-attempt give-up for network/socket failures; the attempt counter resets
  after a successful connection and `OFFLINE` is reserved for non-retryable states (history
  fetch failure, an unavailable/unsupported adapter or endpoint). On every reconnect - and
  once on the first socket connection when at least one bar should already have closed since
  the initial history fetch (evaluated as soon as the socket has opened and the REST history
  and app clock are known) - a separate gap-refetch worker (`ochart-live-gap-<pane>`) refetches
  recent REST history covering the bars that closed while disconnected (limit = bars expected
  since the last closed bar plus a small margin, capped by venue depth) while the socket
  resumes immediately: the REST call never blocks `State::Live` or incoming frames. A failed
  gap refetch shows `history refetch after reconnect failed (retrying)` in the pane's feed
  error and retries with the same capped backoff until it succeeds or the pane source changes;
  the success clears the error detail. The app merges the result into the pane with
  `merge_history(KeepExisting)` (no duplicates, no rewrites of existing closed bars, conflicts
  reported in the pane's feed error), refreshes the history cache and re-establishes the
  forming bar. A pane whose history fetch failed (or whose adapter is unavailable) reports
  `OFFLINE`/`ERROR`; cached bars stay on the chart and are never shown as live. An `OFFLINE`
  pane shows a **Retry** button in its header: Retry cancels any old feed work, resets the
  pane, paints any cached bars for that series, fetches history again, moves the chip to
  `CONNECTING` and resumes `LIVE` streaming once the new WebSocket handshake succeeds.
  Re-selecting the same live venue (Venue dropdown), symbol or timeframe on an
  `OFFLINE`/`ERROR` pane also retries it. All retries reload from history, so recovered bars
  are normalized without duplicates or gaps.
- **Venue clock for the countdown:** live panes sample the venue's server-time endpoint on the
  background `ochart-clock-<venue>` worker (60 s refresh, 15 s retry after failure; a failed
  sample keeps the last offset or falls back to the local clock) so the candle-close countdown
  under the last-price tag counts to the venue's candle close rather than the PC's clock. See
  **Candle-close countdown** in section 3.
- **Explicit states:** each live pane has a state chip in its header and the active pane's state
  drives the status strip:

  | Chip | Meaning |
  |---|---|
  | `CONNECTING` | History loading (or cached bars previewing a background refresh) or the WebSocket handshake in progress. |
  | `LIVE` | Streaming; the latest bar is not significantly behind the app clock. |
  | `RECONNECTING` | Connection lost, closed or refused; backing off before the next automatic attempt (keeps retrying while the pane is active). |
  | `STALE` | Connected but no valid live data for 30 seconds. A new message clears it. |
  | `DELAYED` | Streaming, but the latest bar is more than 5 seconds behind the expected bucket end. |
  | `OFFLINE` / `ERROR` | History fetch failed or the adapter/endpoint is unavailable or unsupported (for example a venue removed from the build). Transient socket failures stay `RECONNECTING` instead. Press the pane body **Retry** (history/adapter failure) or the header **Retry** button (`OFFLINE`), re-select the same venue/symbol/timeframe, or pick another source. |

- **Isolation and cancellation:** a failing venue affects only its own pane; other panes keep
  streaming. Changing venue, symbol, timeframe or layout cancels that pane's history fetch and
  WebSocket thread (cooperative cancel token checked during connect/read/backoff) and ignores
  any late messages from the previous connection. Choosing `DEMO` cancels all live threads for
  the pane and restores deterministic synthetic data.
- **Symbol catalog:** startup prewarms every live venue's background instrument-list refresh
  (`ochart-symbols-<venue>`, at most three workers at a time) and selecting a live venue also
  ensures its list is current; discovery uses the venue's public instrument endpoint (for
  example Binance `/api/v3/exchangeInfo`, Coinbase products with cursor paging, Kraken asset
  pairs, Hyperliquid meta, Deribit futures) when the venue's list is missing or its cache is
  older than 24 hours, while a fresh (<24 h) cache is reused without contacting the venue.
  Every symbol carries a description and an honest market type (`Spot` for the six spot
  venues, `Perp` for Hyperliquid and Deribit perpetuals, `Future` for Deribit dated futures);
  cache files are format v2 with those fields and old v1 files still load (their metadata is
  upgraded from the adapter). A failed refresh never blocks the pane and keeps the previous
  list (or the default symbols) searchable; failed venues are not retried automatically until
  an explicit gesture. See sections 4 and 15 and [docs/adapters.md](adapters.md) for each
  venue's scope and exclusions.
- **Terms and attribution:** live data comes directly from the venue's public keyless endpoints
  with no API key and no OChart server. It is for your private local instance only; venue terms,
  attribution and rate limits apply (About shows the attribution, terms class, terms snapshot
  date and rate-limit summary per venue; the Venue picker tooltip shows them for the active
  venue). Respect each venue's terms and do not redistribute the data.
- **Limitations:** a 1-hour real-endpoint live soak test remains a manual release check;
  keepalive text, reconnect gap refetch and scroll-left pagination are verified against local
  mock HTTP/WebSocket servers in the automated suite (not yet against every real venue
  endpoint), and live feeds require network access, so the demo workspace and `--smoke` stay
  completely offline. Tick timeframes depend on each venue's public trade stream: the opt-in
  `live_trade_smoke_all_venues` live smoke passed across all seven venues on 2026-12-27
  (history fetch where available plus live trade stream parsing; counts/timings recorded in
  [docs/testing.md](testing.md) section 3.8), while the automated suite uses synthetic fixtures
  and local mock servers. Only Binance and Deribit support older tick-bar paging today.

## 11. Importing data

`Ctrl+O` (or the palette **Import data...**) opens the **Import data** dialog:

- **File:** path input + **Browse...** (native Windows open dialog in the windowed app), an
  **Auto** / **CSV** / **JSON** format dropdown, a **Timestamp unit** dropdown (Auto-detect,
  Seconds, Milliseconds, Microseconds) and a **Duplicate timestamps** policy dropdown (Keep
  latest, Keep first, Reject duplicates), plus the **Dataset name** and format fields.
- **Optional column mapping:** six text fields (`time`, `open`, `high`, `low`, `close`,
  `volume`). Leave all six blank for automatic alias detection, or fill all six with source
  column names (case/separator-insensitive); a partial map is rejected with a clear message
  instead of guessing.
- **Preview:** **Preview** parses the file on the data worker without saving anything and shows
  the detected timestamp unit, columns, row counts (read / accepted / duplicates removed /
  skipped), the first valid rows and skipped-row details. Changing the path, format, unit,
  duplicate policy or any mapping field clears the preview.
- **Import:** runs on the background worker (`ochart_data::import_reader` with the selected
  options) and saves accepted bars with `save_imported_dataset` as `<name>.ochb` plus
  `<name>.meta.json` under `%LOCALAPPDATA%\OChart\datasets`. The result phase shows bars
  imported, rows read/accepted, duplicates removed, skipped rows, timestamp unit, saved path,
  skipped-row details or the error, with **Import more**, **Open in active pane** (when
  successful) and **Close** buttons. **Cancel** during a run cancels the cooperative token;
  completion and failure also raise a toast (toasts appear once the dialog closes).
- **Cancel racing completion:** the app always keeps the last finished import report, even if
  the worker finishes saving while you are cancelling or after you closed the dialog; the saved
  dataset is preserved and the report is shown (or kept in `last_import`) instead of being
  dropped.
- **Open imported dataset in the active pane:** loads `<name>.ochb` on the data worker
  (`ochart_data::load_dataset`), replaces the active pane's series with the dataset bars and
  labels the pane `DATASET <name>`, venue `DATASET`, with the feed state explicitly
  `OFFLINE` (local cached bars, never live). The pane binding (dataset name + timeframe)
  persists across restart and reloads the dataset from the datasets folder. Switching the pane
  back to a demo symbol returns it to the demo feed (`LIVE`). The workspace `datasets` record
  list is not populated by this build; the pane's dataset id references the dataset name.
- **Import rules (merged in `ochart-data`, see [docs/data-format.md](data-format.md)):**
  delimiter detection (comma, semicolon, tab), UTF-8 BOM stripping, RFC 4180 quoting, header
  detection and positional fallback, JSON array or conventional rows key, column aliases,
  timestamp unit detection (or explicit override), ISO-8601, row validation, duplicate policy,
  limits (1,000,000 rows default, 512 MiB file, 1 MiB line) and safe dataset names (reserved
  Windows device names rejected).

## 12. Exporting and workspace transfer

The top-bar **Export and import** icon button, `Ctrl+Shift+E` or palette commands open the
**Export and import** dialog. Rasterization, PNG encoding, CSV/workspace file writes and
workspace import parsing run on background workers (`ochart-export` and `ochart-persist`);
the CSV text assembly and the PNG display-list build happen in the app before the job is handed
to the export worker, and each section shows its status (Not exported yet / Working / Done /
Failed):

- **PNG image (active pane):** type an output path (or **Browse...**), choose **2x resolution**
  (doubles the pixel dimensions and re-scales the chart vectors/text) and **Include drawings**
  (off removes all drawings, selection outlines, handles, pending previews and crosshair), then
  **Export PNG**. The pane is cloned, re-laid out at the export size, rendered with the
  CPU reference rasterizer (deterministic bitmap text), encoded with the WIC `ImageCodec`
  (`ochart-platform-windows`) and written by the export worker. Exported dimensions equal the
  active pane's rendered chart rectangle (x1 or x2). Palette commands `export.png` also use
  the dialog's path/options.
- **CSV data (active pane bars + study values):** **Export CSV** writes a header
  `time,open,high,low,close,volume` followed by one column per study plot named
  `<instanceId>.<plotId>` (for example `SimpleMovingAverage.sma`), then one row per closed
  bar in the active pane. `time` is UTC epoch milliseconds; warmup/NaN values and plots of
  studies that are not ready are empty cells (never stale or zero). Palette command `export.csv`.
- **Workspace JSON export:** **Export workspace** serializes the current workspace document
  (preferences, watchlist, all four pane configurations, studies, drawings, dataset metadata;
  never webhook secrets) through `ochart-storage` `export_workspace` to a pretty-printed,
  validated JSON file. Palette command `export.workspace`.
- **Workspace JSON import:** enter/pick a file, choose **Replace** or **Merge**, click
  **Import workspace...**. The persistence worker reads, migrates and validates the file; a
  confirmation modal summarises the document counts and explains the mode before anything is
  applied: **Replace** discards the current workspace preferences, watchlist, studies and
  drawings and installs the imported document; **Merge** keeps the current workspace and adds
  non-duplicate imported watchlists, studies, drawings and datasets (exact duplicates are
  skipped, conflicting ids receive fresh `-imported` ids), rebinding imported studies/drawings
  to the active layout so they are visible. Invalid JSON, schema violations, size limits or
  missing files are reported as "Failed: ..." in the dialog (and as a toast) without opening the
  confirmation or modifying the workspace. **Cancel** aborts the import. After applying, the
  workspace is persisted on the background worker and panes reload.
- **Export defaults** (2x resolution, include drawings) are also editable in Settings and are
  persisted in the preferences sidecar.

## 13. Settings

![OChart desktop shell in the light theme](images/app-shell-light.png)

*Light theme shell (CPU golden); `Ctrl+Shift+T` toggles dark/light and Settings offers Dark, Light and High contrast.*

`Ctrl+,` or the gear icon opens **Settings**; changes apply immediately, persist through the
background persistence worker, and **Done** or `Esc` closes the dialog:

| Control | What it does |
|---|---|
| Theme | Dark / Light / High contrast. `Ctrl+Shift+T` toggles dark/light (from high contrast it returns to dark); the palette offers all three. |
| Display timezone | Same list as the status-strip dropdown; applies to axes, legend/readouts and clock immediately (view-only). |
| Magnet snap | Persistent always-snap mode (same as the left drawing toolbar `MAG` toggle): drawing anchors and crosshair price snap to the nearest bar OHLC with or without `Ctrl`. Off by default: movement is free and holding `Ctrl` snaps temporarily. |
| Reduce motion | Stops the toolkit's rotating busy spinner and disables motion. |
| Alert sound | Master switch for the alert beep: a triggering rule beeps only when both its own **Play sound on trigger** switch and this setting are on. Native notifications always fire. |
| Allow local/private webhook endpoints | Explicit opt-in for the webhook SSRF policy: when on, rule webhook URLs may target loopback/private/link-local addresses (for example a local test receiver); when off they are rejected in the editor and again before every delivery attempt. |
| Compute swarm: concurrency (1-16 workers) and work budget (100-1,000,000 units) | Passed to `SwarmConfig` whenever studies run through the compute swarm or a comparison runs. |
| Run studies with the compute swarm | Off: incremental `IndicatorRuntime` on the study worker. On: `ComputeSwarm` for study batches. Toggling immediately recomputes studies on loaded panes through the newly selected path. |
| Export defaults: PNG at 2x resolution, PNG includes drawings | Initial values used by the Export and import dialog and the `export.png` command. |
| **Chart settings...** button | Opens the Chart settings dialog (also available from the top-bar **Chart settings** icon button and the palette command `app.chart_settings` / **Open chart settings**, no default shortcut). |

### Chart settings dialog

![Chart settings dialog - Symbol tab](images/chart-settings-modal.png)

*Chart settings dialog, Symbol tab (CPU golden, 1440x900): left tab list (Symbol, Status line, Scales and lines, Canvas), six candle colours each with its own visibility switch, and the footer with Reset defaults, Cancel and OK.*

![Chart settings dialog - Canvas tab](images/chart-settings-canvas.png)

*Canvas tab: background mode and solid/gradient colours, grid and watermark controls.*

![Colour picker](images/chart-settings-picker.png)

*Colour picker opened from the Canvas tab's Grid colour row: current colour, 6 x 4 preset swatch grid, validated hex field and opacity slider/numeric input.*

The dedicated **Chart settings** modal (about 820 DIP wide: left vertical tab list plus content panel; every tab and the footer fit a 1024x640 window without scrolling) edits every chart appearance control. All edits change a **live preview** rendered on every pane chart and in the status strip immediately without resetting the view, zoom, drawings or studies, and persist only when confirmed (`app-prefs.conf` `chart.*` keys plus the workspace `show_grid`/`show_crosshair` mirror):

| Tab | Controls |
|---|---|
| Symbol | Six candle colour rows — **Candle body up**, **Candle body down**, **Candle border up**, **Candle border down**, **Candle wick up**, **Candle wick down** — each with its own visibility checkbox. Hiding a body removes its rectangle (fill and outline) while the wick and an outline-only border remain; hiding a border removes only the outline; hiding a wick removes the wick line. The default bullish body is hollow (theme background shows through); with a gradient background hollow bodies stay transparent. Doji bars use the neutral theme colour: their wick is drawn while either wick switch is on and their 1 px body tick while either body switch is on (border switches do not affect doji ticks). |
| Status line | **Show status line OHLC and change** (default on) and **Display timezone** (same bundled zone list as Settings and the status strip; previews live on the time axis, status clock and hover timestamps; stored timestamps stay UTC). |
| Scales and lines | **Show price scale** (right axis), **Show time scale** (bottom axis), **Axis text colour**, **Show last-price line** (dashed line, label tag and countdown), **Price line colour**, **Show countdown**, **Show crosshair** and **Crosshair colour**. Hidden scales reserve no space: the plot expands into the axis column/strip while pan/zoom, crosshair and drawings keep working. Hiding the last-price line also hides the countdown. |
| Canvas | **Background mode** (**Solid** / **Gradient**) plus **Background (solid)**, **Gradient top** and **Gradient bottom** colours (Solid uses Background; Gradient uses Gradient top and Gradient bottom painted as 32 horizontal bands); **Show grid** + **Grid colour**; **Show watermark** (default off), **Watermark text** (single line, control characters stripped, whitespace collapsed, capped at 40 characters; default `OCHART`) and **Watermark colour** (default is the theme's muted text at `35% alpha`; drawn centred in the primary plot behind the grid and candles). |
| Footer | **Reset defaults** resets every tab's settings and the display timezone (UTC) in the live preview immediately and keeps the dialog open; **Cancel** reverts to the snapshot taken on open; **OK** commits and persists. |

**Live preview, OK, Cancel and Reset defaults.** Opening the dialog snapshots the committed chart
settings and display timezone. Every edit — switches, dropdowns, watermark text and colour picker
picks — updates the live preview; nothing is written to the settings or the sidecar while editing.
**OK** commits the preview (marking the workspace dirty only when something changed, so the
sidecar persists with the next autosave) and closes the dialog. **Cancel**, `Esc`, the modal close
button and scrim clicks discard the preview and restore the chart settings and timezone from the
snapshot; the reverted state stays persisted unchanged. Because editing only touches the preview,
an autosave triggered by another feature during editing never stores unconfirmed picks.
**Reset defaults** resets the preview to the theme defaults and UTC: the dialog stays open, Cancel
still restores the snapshot taken on open, and OK commits the defaults.

**Colour picker.** Every colour row shows the resolved colour swatch and the current hex value as
a button (for example `#2FBF8F`); activating the button opens the colour picker modal above the
dialog:

- **Presets**: a 6 x 4 swatch grid including the dark and light theme defaults (backgrounds, grid,
  axis text, crosshair, neutral, bullish, bearish) plus accents. The swatch matching the current
  RGB is highlighted; clicking it (or focusing it with `Tab` and pressing `Space`/`Enter`) applies
  it while keeping the current opacity.
- **Hex**: `#RRGGBB` (opaque) or `#RRGGBBAA` (with alpha), case-insensitive, surrounding
  whitespace ignored. Valid input applies immediately and syncs the opacity percentage; invalid
  input shows a visible `Invalid colour: ...` message (carried in the semantics tree) and leaves
  the previous preview colour untouched until corrected. An empty hex field is invalid: use
  **Use theme default** to clear the override.
- **Opacity**: slider (click/drag, arrow keys, `Home`/`End`, `PageUp`/`PageDown`) and a 0-100%
  numeric input (`Enter` commits). Opacity is the alpha channel applied to the current RGB and
  refreshes the hex value.
- **Use theme default** clears the field's override (`None`) so it follows the active theme again
  and shows the theme colour and opacity; any other picker edit stores an explicit override.
- **Done**, `Esc` (when focus is not inside the hex text field), the close button or a scrim click
  closes the picker and returns to the dialog with the already-previewed colour kept (Cancel or
  Reset defaults on the dialog still discard it). `Esc` inside the focused hex field reverts that
  field's text first, like every text input.

Colour overrides are `None` (theme default) unless picked. For fields that derive from another setting, clearing the override falls back to that setting's current value: **Candle body up** follows the current background (solid background, or gradient top in Gradient mode) and **Gradient top** follows the current **Background** override, so the dialog row, the picker's Current value/hex and its highlighted preset always agree.  Switching the app theme keeps explicit
overrides while cleared fields follow the new theme. Leaving the watermark text empty while
editing keeps the last non-empty text (default `OCHART`). **Reset defaults** also returns the
watermark draft to `OCHART` and the timezone dropdown to UTC.

## 14. Keyboard shortcuts

![Command palette filtering registered commands](images/command-palette.png)

*Command palette (`Ctrl+K`) over the registered command registry (CPU golden).*

The complete, verified map is in **[docs/shortcuts.md](shortcuts.md)**. Most used:

| Shortcut | Action |
|---|---|
| `Ctrl+K` | Command palette (toolkit built-in; type to filter commands, `Up/Down`, `Enter` to run, `Esc` to close) |
| `Ctrl+O` | Import data... |
| `Ctrl+Shift+E` | Export and import dialog |
| `Ctrl+Shift+A` | Open the Alerts dialog (rules tab) |
| `Ctrl+,` | Open Settings |
| `F1` | About OChart (version, licences, adapter notices, **Copy diagnostics**) |
| `Ctrl+S` | Enqueue workspace snapshot (background worker; status strip shows Saving... then **Workspace saved**) |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo view, drawing and study edits (200 steps) |
| `Ctrl+Shift+T` | Toggle dark / light theme |
| `Ctrl+B` | Toggle watchlist |
| `Ctrl+Shift+1`..`4` | Layout: single pane, 2 vertical, 2 horizontal, 4-pane grid |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Zoom in / zoom out / reset active chart view |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` / `Ctrl+D` | Drawing copy / cut / paste / duplicate |
| `Delete` / `Backspace` / `F2` / `Ctrl+L` | Delete drawing(s) / edit text drawing / lock-unlock selection |
| `F3` / `F4` | Drawing properties dialog / add or remove the armed tool on the favourites toolbar |
| `Enter` (Path/Brush pending) | Finish the pending Path or Brush drawing (Esc cancels) |
| `Ctrl+Shift+]` / `Ctrl+Shift+[` | Bring drawings to front / send to back |
| `Esc` | Toolkit built-in: close palette/dropdown/menu/modal, revert a focused field first, or cancel a pending chart drawing preview and return to Select; never exits the app |
| `Space` (replay active) | Play/pause replay (when focus is not on a control that consumes Space; a focused button is activated instead) |
| `Left` / `Right` (replay active) | Step back / reveal one more bar (when no text field, dropdown, tab, slider or list has focus) |
| `Up` / `Down` (replay active) | Next faster / slower replay speed (1x, 2x, 5x, 10x, 50x) |
| `Alt+F4` / window close | Exit (pending changes flushed to a snapshot by the persistence worker) |

Single-key character shortcuts are suppressed while a text or numeric field is focused; a modal
suppresses global app shortcuts while open. Replay keys apply only while replay is active, no
overlay is open and a drawing tool is not armed. Alerts commands are also in the command palette
(**Alerts...**, **Notification center**, **Alerts: new rule...**). The UI Automation keyboard
equivalent is described in [docs/accessibility.md](accessibility.md).

## 15. Where your data lives

| Path (under `%LOCALAPPDATA%\OChart`) | Contents |
|---|---|
| `workspace\workspace.json` | Current checksummed workspace snapshot (preferences, watchlist, layouts with **all four pane slots**, studies, drawings, alert rules, dataset metadata) |
| `workspace\workspace.json.bak` | Previous good snapshot, rotated on every snapshot |
| `workspace\journal.jsonl` | Append-only journal of saved documents since the snapshot; replayed on start |
| `workspace\app-prefs.conf` | UI sidecar written atomically (temp file, `sync_all`, rename) by the persistence worker: `theme` (`dark`/`light`/`high_contrast`), reduced motion, alert sound, local webhook opt-in, swarm workers/budget, `study_swarm`, `export_scale_2x`, `export_include_drawings`, watchlist visibility and the chart appearance block `chart.body_up`, `chart.body_down`, `chart.border_up`, `chart.border_down`, `chart.wick_up`, `chart.wick_down`, `chart.background`, `chart.gradient_top`, `chart.gradient_bottom`, `chart.grid`, `chart.crosshair`, `chart.axis_text`, `chart.price_line`, `chart.watermark` (each empty for theme default or `#RRGGBB`/`#RRGGBBAA`), `chart.background_mode` (`solid`/`gradient`), `chart.show_body_up`, `chart.show_body_down`, `chart.show_border_up`, `chart.show_border_down`, `chart.show_wick_up`, `chart.show_wick_down`, `chart.show_grid`, `chart.show_crosshair`, `chart.show_price_scale`, `chart.show_time_scale`, `chart.show_price_line`, `chart.show_countdown`, `chart.show_status_ohlc`, `chart.show_watermark` (`0`/`1`), `chart.watermark_text`, `drawing_favourites` (comma-separated tool ids), `drawing_toolbar_x` and `drawing_toolbar_y` (logical offset of the floating favourites strip inside the active chart area). Unknown keys and malformed values are ignored; an old sidecar without any `chart.*` line keeps the workspace `show_grid`/`show_crosshair` preferences |
| `workspace\alert-state.json` | Authoritative alert state written atomically by the persistence worker beside the workspace: full rule definitions (including webhook URL and opaque secret id), per-rule baselines, `once_triggered` flags, persisted dedupe keys and the redacted History log (with delivery attempts). Never contains secret values. The workspace document `alerts` array holds a lossy mirror for schema compatibility |
| `workspace\alert-state.json.corrupt` | Quarantined invalid alert state file; the app starts with no rules and shows a recovery warning |
| `workspace\symbols-<venue>.cache` | Cached discovered instrument list per live venue in format **v2** (plain text header `ochart-symbol-cache\tv2\tVENUE\tfetched_at_ms` + one symbol per line with symbol, venue symbol, display name, base, quote, market type `spot`/`perp`/`future` and description; written atomically by `ochart-symbols-<venue>` workers, 24 h TTL; legacy v1 five-field files still load and their metadata is upgraded from the adapter; not part of the workspace document or export) |
| `workspace\symbols-<venue>.cache.corrupt` | Quarantined corrupt symbol cache; ignored with a visible recovery warning and the default symbols are used until the next successful refresh |
| `workspace\live-cache\live-<hash>.cache` | Cached closed history per live venue/symbol/timeframe (validated tab-separated text header + bars; written atomically by the `ochart-live-cache` writer thread; 24 h TTL, max 48 files / 2,000 bars per series / 1 MiB per file / 12 MiB total; not part of the workspace document or export) |
| `workspace\live-cache\live-<hash>.cache.corrupt` | Quarantined corrupt/oversized/misnamed history cache file; ignored with a visible recovery warning and re-fetched on the next live load |
| `secrets\<id>.bin` | DPAPI-encrypted (current Windows user) webhook signing secret blobs referenced by `webhook_secret_id`. Remove a blob by deleting the rule that uses it; they are never written to the workspace, logs or exports |
| `workspace\workspace.corrupt.<n>.json` | Quarantined corrupt files, preserved and never deleted |
| `workspace\*.tmp` | Temporary files left by a crash; removed with a warning on next start |
| `datasets\<name>.ochb` + `<name>.meta.json` | Imported datasets (checksummed columnar bars + metadata) |
| `logs\crash-YYYYMMDD-HHMMSS-mmm.log` | Local crash logs written by the panic hook (UTC timestamp, version, thread, panic location and sanitized message) |
| `logs\errors.log` | Local non-fatal error lines (for example a GUI startup failure), sanitized |

- **Saved:** theme, display timezone, magnet snap, watchlist symbols, active layout mode, active
  pane, all four pane symbols/venues/timeframes/dataset sources, studies with scalar settings,
  drawings (time/price anchors, tool, pane/layout and venue/symbol binding, colour/width/line style/opacity/fill/font/labels, text, lock/visibility, z-order), alert rules
  (workspace mirror) with the full alert state, dedupe keys, log and delivery attempts in
  `alert-state.json`, chart appearance settings (sidecar `chart.*` block; `show_grid` and
  `show_crosshair` are mirrored in the workspace `preferences`, so they also restore from the
  workspace alone when the sidecar is missing), and the other sidecar values listed above.
  Webhook secrets live only in DPAPI blobs under `secrets`.
- **Background persistence:** workspace saves (`save_document`), snapshots (`snapshot`), the
  alert-state sidecar and prefs writes run on the dedicated `ochart-persist` worker thread
  through a channel; the UI thread only enqueues requests and drains acknowledgements. Edits and
  alert state changes are autosaved after a 250 ms debounce and snapshotted every 30 seconds
  while editing, on `Ctrl+S`, and on exit. Alert webhook deliveries run on the separate
  `ochart-alert-webhook` worker; live history fetches on `ochart-live-hist-<pane>`, live
  WebSocket streams on `ochart-live-ws-<pane>`, reconnect gap refetches on
  `ochart-live-gap-<pane>`, live history cache writes on `ochart-live-cache`, symbol-catalog
  refreshes on `ochart-symbols-<venue>` and venue server-clock samples for the countdown on
  `ochart-clock-<venue>`. The undo stack retains 200 edits.
- **Theme mapping:** Dark is stored as `dark` and Light as `light` in both the workspace
  document and the sidecar. High contrast is stored as `theme=high_contrast` in the sidecar and
  as `system` in the workspace document's `preferences.theme` (the remaining schema value,
  reserved for high contrast by OChart); loading prefers the sidecar and falls back to the
  workspace mapping, so high contrast survives restart even if the sidecar is missing.
- **Restore:** startup restores the workspace document (including hidden pane slots, studies and
  drawings) before loading pane data; invalid saved drawing/study records are skipped with a
  visible notice. Pane histories reload on the data worker.
- **Recovery:** if the snapshot is corrupt the store restores the backup, discards incomplete
  journal tails, preserves corrupt files as `workspace.corrupt.<n>.json` and never deletes user
  data. OChart shows a recovery banner with **Details** and **Dismiss**, plus a `Recovered`
  button in the status strip.
- **Crash and error logs:** written **only** under the `logs` folder in the app data directory. The panic hook
  records timestamp, version, thread name, panic location and a sanitized panic message; it
  never records environment variables, command-line arguments, file contents, market data or
  credentials. Credential-looking fragments (`secret`, `token`, `password`, `api_key`,
  `authorization`, `webhook`, ...) in unquoted (`token=abc`), quoted (`token="abc"`),
  spaced (`password = "abc"`) and JSON key/value (`"api_key": "sk-..."`) forms are replaced with
  `[redacted]`, and absolute Windows paths (drive-letter or UNC roots, such as the workspace
  path) are replaced with `[path]`; relative source locations are kept. Logs are **never
  uploaded**; there is no telemetry. Multiple crashes in the same millisecond get distinct
  files. On exit (and when the window closes) the export and study workers are joined after an
  in-flight job so a PNG/CSV write or study computation is not cut off.
- **Backups:** copy the `%LOCALAPPDATA%\OChart\workspace` folder while OChart is closed, or use
  **Export workspace**. Only one running OChart process should own a workspace folder.
- **Uninstall** keeps `%LOCALAPPDATA%\OChart` unless you confirm removal in the interactive
  uninstaller prompt; silent uninstall always keeps it.

## 16. Data sources, privacy and your responsibilities

- **Offline by default:** the demo workspace, CSV/JSON import, replay and `ochart --smoke` use
  only local synthetic data and make **no network connection**. Network access happens only when
  you explicitly (a) select one of the seven wave-1 keyless venues (Binance, Bybit, OKX,
  Coinbase, Kraken, Hyperliquid, Deribit) for a pane, which opens a direct connection from your
  PC to that venue's public REST and WebSocket endpoints, or (b) save an alert rule with a
  webhook URL, which POSTs to that endpoint when the rule triggers.
- **Keyless public feeds:** no API key, account or OChart server is involved; connections go
  directly from your PC to the venue's public market-data endpoints. Keyless does not mean
  licence-free: data is for your private local instance only, provider terms, attribution and
  rate limits apply, and OChart does not redistribute market data or display it publicly. The
  venue descriptor in About and the Venue picker records the attribution, terms class, terms
  snapshot date (2026-12-25), docs URL and rate-limit summary; re-check
  [docs/data-sources.md](data-sources.md) before relying on a venue.
- **Webhooks:** outbound signed POSTs go only to URLs you configure on a rule and only when that
  rule triggers. Loopback/private targets are blocked unless you enable Settings > **Allow
  local/private webhook endpoints**; redirects are never followed; secrets come from DPAPI
  blobs and are never logged or persisted in plaintext.
- **Offline and explicit states:** the demo source, local datasets, CSV/JSON import, replay
  setup and alert evaluation work with no network. A pane showing a local dataset is explicitly
  labelled `DATASET` and `OFFLINE`; a live venue pane that loses its feed is labelled
  `RECONNECTING`, `STALE`, `DELAYED` or `OFFLINE` and is never shown as `LIVE`.
- **Privacy:** no telemetry, analytics, trackers, ads or automatic uploads. Crash and error logs
  stay on your PC under `%LOCALAPPDATA%\OChart\logs` and are never uploaded automatically.
  Exported workspace JSON files contain preference, study, drawing and rule definitions only -
  no webhook secrets (secret values are not stored in the workspace schema).
- **About > Copy diagnostics** copies version, renderer, theme, timezone, DPI, viewport, layout,
  active pane, study summary, swarm on/off and schema version only - no secrets, paths or
  market data.

## 17. Troubleshooting

| Symptom | What to do |
|---|---|
| A study shows `error` in the legend | Open **Studies** > the row's status tooltip or **Diagnostics...** for the message. The compute swarm reports "work budget exhausted" when Settings' work budget is too small for the active pane's bars and study count; raise the budget or turn the compute swarm off. Invalid settings are rejected in the editor before they can be applied. |
| An alert rule never triggers | Rules evaluate **closed** bars only; verify the rule is enabled, the series picker matches the pane (venue/symbol/timeframe), and remember the first closed bar after creating/restarting only sets the baseline. Check the **History** tab for "Missed bars skipped", "Duplicate suppressed" or disabled crossings, and check the rule status line (a `Once` rule needs **Re-arm** after triggering). |
| Webhook delivery says `blocked` | The URL failed SSRF validation (for example loopback without the opt-in, a redirect, a non-http scheme) or no secret is stored for the rule. Enable Settings > **Allow local/private webhook endpoints** for local receivers, or edit the rule and re-enter the secret. `HTTP 5xx` and transport errors are retried up to 3 attempts and shown in History. |
| No alert beep | The beep needs both the rule's **Play sound on trigger** switch and Settings > **Alert sound**. Native notifications, toasts and the notification center do not depend on either switch. |
| A live pane shows `OFFLINE` / `ERROR` | The history fetch failed or the venue adapter/endpoint is unavailable or unsupported. Transient socket drops and refused handshakes do not give up: the pane shows `RECONNECTING` and keeps retrying automatically with capped backoff (250 ms up to 5 s), backfilling the gap when it reconnects. For an `OFFLINE` pane press the **Retry** button in the pane header (or re-select the same venue/symbol/timeframe) to refetch history and reconnect; for history/adapter errors read the detail under **Couldn't load <symbol>** and press the pane **Retry**, pick another venue/symbol, or switch back to `DEMO` (which works offline). |
| The Symbol dropdown only shows a few default symbols, or its status row says the refresh failed | Symbol discovery for the active venue failed (network error, venue HTTP error or a missing adapter) or is still loading. The cached/default symbols stay searchable and the pane's live feed is unaffected. Open the Symbol dropdown and select the status row (or re-select the venue / wait for the next refresh after 24 hours) to retry; check the error text in the status row or Symbol tooltip. |
| A symbol is missing from the dropdown | The adapter lists only each venue's documented tradable scope (for example non-trading/expired instruments, out-of-allowlist quotes, Hyperliquid spot pairs and Deribit options are excluded); see [docs/adapters.md](adapters.md) section 3 for per-venue exclusions and live counts. |
| A live pane shows `STALE` or `DELAYED` | `STALE`: no valid live data arrived for 30 s (it clears on the next message). `DELAYED`: the latest bar is more than 5 s behind the expected bucket end. Check your connection and the venue's status; cached bars stay visible and are not shown as live. |
| Replay shows `BUFFERING` | Playback reached the currently available bars while more remain in the series. Resume once more data is available; nothing is skipped. |
| Replay jump/start says the date is invalid | Use `YYYY-MM-DD` (UTC midnight), Unix epoch milliseconds (10+ digits) or a 1-based bar number. Out-of-range values clamp to the first/last bar; impossible calendar dates such as `2026-02-31` are rejected. |
| A venue/symbol/timeframe/watchlist/dataset change is refused during replay | Exit replay first: the replayed pane's source is locked until replay ends so the cursor view cannot be corrupted. Undo/redo and workspace import end replay automatically before applying. |
| Alerts do not fire notifications or webhooks while replaying | Expected: replay evaluates alerts only in a sandbox preview (`alerts preview only` in the replay bar; notice in the Alerts dialog). Exit replay and let live closed bars arrive (or buffered bars apply on exit) for real delivery and persisted history. |
| Webhook secret is lost after copying the workspace folder | Secrets are DPAPI-encrypted per Windows user and stored separately under `%LOCALAPPDATA%\OChart\secrets`. Re-enter the secret on the rule to store a new protected blob. |
| An exported PNG looks different from the window | PNG export uses the deterministic CPU reference rasterizer with the built-in bitmap font on the export worker, not DirectWrite; chart geometry, drawings and study plots match the active pane at the chosen scale. |
| PNG/CSV export fails with "Enter an output ... path first" | Type a full path in the Export and import dialog (or use **Browse...** in the desktop window), then run the export again. |
| Workspace import fails | The Export dialog shows `Failed: ...` with the validation/migration/size error; nothing was applied. Check that the file is a JSON workspace export (not a checksummed snapshot envelope). |
| A pane shows `OFFLINE` after opening a dataset | Expected: a pane showing an imported `.ochb` dataset is labelled `DATASET <name>` and `OFFLINE`. Pick a demo symbol/timeframe to return to the demo feed. |
| A pane shows "Couldn't load <symbol>" or "No bars for this range" | The background demo/dataset load failed or returned no bars; press **Retry**, or pick another symbol/dataset. |
| "Workspace recovered" banner on start | The previous snapshot or journal tail was corrupt or saved study/drawing records were invalid; OChart restored the backup, preserved corrupt files and skipped invalid records. Press **Details** to see the warnings and **Dismiss** (or `Recovered`) when done. |
| "This workspace was created by a newer version" | Update OChart; older builds refuse to modify newer files. |
| An imported CSV skips rows or fails | Use **Preview** to see the validation report before importing; check the format choice, timestamp-unit override, duplicate policy and that a column map fills all six names (or none). |
| `Esc` does not close the window | By design: the toolkit uses `Esc` to close the palette/popup/modal or revert a focused field first, and the chart uses it to cancel a pending drawing. Close the window or press `Alt+F4`. |
| OChart crashed | A local crash log is in `%LOCALAPPDATA%\OChart\logs\crash-*.log` (never uploaded automatically). Restart OChart; the workspace recovers from the last good snapshot/journal, and any quarantined corrupt file stays beside it. |

## 18. Follow-ups and known limitations

- **Alerts:** alert rules/state are app-local (`alert-state.json` + DPAPI secrets) and are
  **not** transferred by **Export workspace** / workspace import; the workspace document keeps a
  lossy alert mirror only. Alert level lines are display-only (edit the level in the rule
  editor). Webhook delivery is at-most-once across crashes: a crash after a trigger but before
  the background worker finishes loses that delivery; there is no persisted retry queue.
- **Replay:** replay runs on the active pane only; the replay bar has no drag scrubber (use
  jump/step/speed). Starting replay on a pane that is still loading is refused with an inline
  error until the pane has bars. While replay is active the replayed pane's source is locked
  (see section 10); replay alerts are sandbox previews only and are never persisted or
  delivered.
- **Live feeds:** a 1-hour live soak across venues is a manual release check (not automated in
  CI); keepalive text, reconnect gap refetch and older-history pagination are verified against
  local mock HTTP/WebSocket servers in the automated suite (not yet re-run against every real
  venue endpoint with the new keepalive/refetch path); rate-limit budgets follow each adapter's
  descriptor. Real-endpoint smoke runs are opt-in and outside the gate.
- **Symbol catalog:** discovery lists only each venue's documented tradable scope (Binance 1,200,
  Bybit 467, OKX 1,260, Coinbase 899, Kraken 1,240, Hyperliquid 177 active perps, Deribit 238
  futures/perpetuals on 2026-12-26; totals change as venues list/delist instruments);
  Hyperliquid spot pairs and Deribit options are excluded, Kraken WS v2 `ohlc` rejects some
  REST-listed pairs at subscribe (REST history still works), and the symbol dropdown caps
  results at 30 plus the status row while keeping the active pane symbol shown and selected
  for an empty search. The catalog cache is local to the workspace directory and not
  exported; hidden cache temp files left by an interrupted write are cleaned on startup and
  before the next write; the watchlist remains demo-only. The venue server-clock helper
  (`fetch_server_time`) is provided for the chart countdown and falls back to the HTTP `Date`
  header (whole-second resolution) on Hyperliquid only for its expected HTTP 422 response.
- **Studies/drawings follow-ups:** per-drawing font-size/label-visibility editing in the
  properties dialog (the fields are stored and rendered but currently keep their defaults: 12 px
  labels on), own-pane title formatting (currently the engine renders the study instance id as
  the sub-plot title), study visibility toggles in the panel.
- **Import/export follow-ups:** dataset metadata records in the exported workspace document,
  100k-row import progress reporting, and native DirectWrite text in exported PNGs.
- **Accessibility:** Windows UI Automation now covers the shell semantics tree (buttons, text
  inputs, dropdowns, tabs, list items, toggles, dialogs, status text) with Invoke/Toggle/
  Select/SetValue/Focus dispatch; the chart canvas itself, keyboard chart crosshair navigation
  and an in-app shortcuts screen remain follow-ups ([docs/accessibility.md](accessibility.md)).
- **Verification:** clean Windows 10/11 VM installer/uninstall checks, Narrator/UIA inspection
  of the full app, a manual 1-hour live soak and the release benchmark re-run
  ([docs/testing.md](testing.md)). Crash logs remain local-only under
  `%LOCALAPPDATA%\OChart\logs` and are never uploaded automatically.

## 16. Drawing UX (2026-12-31 parity, issue #127)

The left rail now combines quick tool buttons with **19 category buttons**, each with a `>` arrow
flyout listing every tool in its category (93 persisted tools + 9 cursor modes = 102 tools, backed
by `DrawingTool::ALL_TOOLS` and `ToolCategory::ALL`). Icons are OChart-native vector glyphs; bound
shortcuts appear in flyouts and tooltips. The floating favourites toolbar can host any catalogue
tool (`F4` toggles the armed tool), and its favourites persist in `app-prefs.conf`.

- **Magnets flyout:** Off / Weak magnet / Strong magnet, persisted across restarts (`magnet_mode`
  in `app-prefs.conf`, mirrored to the workspace `snap_to_ohlc` preference). "Snap to indicators"
  is disabled in v1 with an explicit note (no indicator-line snapping logic exists yet, so the
  option is not an inert toggle). Holding `Ctrl` temporarily engages Strong magnet and restoring it returns to the
  persistent mode.
- **Keep drawing:** when armed, placing a drawing immediately readies another of the same tool;
  when off, the cursor returns to Select. Persisted in `app-prefs.conf`.
- **Lock flyout:** Lock/Unlock drawings with counts and Lock all. Lock indicators is disabled in v1
  with an explanatory note.
- **Hide flyout:** Hide/Show drawings with counts (`Ctrl+Alt+H`), Hide/Show indicators (wired to
  study visibility, undoable), Hide positions and orders (positions only; orders are not available
  in v1), and Hide all. Hidden drawings and studies stay persisted until shown again.
  **v1 limitations:** Indicator locking, cross-layout drawing sync, order hiding and indicator-line
  snapping are not available; their flyout items are explicitly disabled with explanatory notes.
- **Remove objects flyout:** Remove drawings / indicators / both with live counts and an "Always
  remove locked drawings" in-place checkbox (locked drawings are preserved by default; clicking
  the checkbox toggles it without closing the flyout). Every removal is undoable (`Ctrl+Z`).
- **Chart utilities:** Measure ruler, Zoom in (drag a rectangle over the plot), Magnets, Keep
  drawing, Object tree toggle, Undo/Redo/Delete.
- **Object tree panel (right side):** tabs **Object tree** / **Data window**; lists the active
  symbol's drawings with `#n` name and type, visibility (eye), lock, clone and delete actions,
  nested `Group N` groups, multi-select (`Ctrl`+click on rows), header actions **Create group**,
  **Clone, Copy**, **Move to** (next pane) and **Manage layout**, and two-way sync with chart
  selection.
- **Interactions:** `Shift`+click temporary Measure readout; `Shift` constrain for angles,
  Square/Circle and fixed Gann increments; `Shift`+drag axis-locked move; `Ctrl`+click
  multi-select; `Ctrl` held at pointer-down and dragged past the click threshold clones the selected drawing(s) and drags the clones, while `Ctrl` pressed mid-drag snaps the original drawing(s) to OHLC; `Ctrl+C`/`Ctrl+V`/`Ctrl+D`;
  `Delete`/`Backspace`/middle-wheel click delete; arrow-key nudge (1 bar / 1 min tick);
  Eraser drag and `Ctrl`+Eraser partial erase of paths, brushes and polylines.
- **Persistence:** all anchors remain UTC ms + price (timeframe-independent) and are stored per
  symbol and layout; undo/redo uses the existing command stack; no new runtime dependencies.

All drawing UX behaviour is exercised by `apps/ochart/tests/drawing_ux_flows.rs`. See
[docs/shortcuts.md](shortcuts.md) for the full shortcut table. Running-app side-by-side QA beside
TradingView remains tracked separately in issue #130.