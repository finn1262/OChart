# OChart user guide

> **Status (2026-12-26, `0.1.0-beta.1` development branch):** this guide describes the native app
> after **Phase B1** (issue #23 part 2a) on top of the merged engine, data, indicator, storage,
> alert and replay crates. **Implemented and usable in this build:** the native Windows window
> and Direct3D 11 shell, the offline demo workspace and chart, watchlist, 1/2/4-pane layouts,
> timeframes, **studies** (add/remove/reorder any of the nine built-ins on the active pane,
> descriptor-driven settings editor, overlay and own-pane plots, crosshair-aware legend,
> background computation, optional deterministic compute swarm with diagnostics and a swarm vs
> single comparison), **drawings** (all eight tools plus Select, data-space anchors persisted in
> the workspace, move/resize handles, Ctrl multi-select, multi-drag, duplicate, copy/cut/paste,
> lock/unlock, hide/show, z-order, text editing, magnet snapping, Shift 45° constraint, measure
> stats, Fibonacci levels, 100+ step undo/redo), **imports** (CSV/JSON dialog with optional
> column mapping, timestamp-unit override, duplicate policy, first-valid-rows preview and
> validation report, saved `.ochb` datasets, and opening a dataset in the active pane as an
> explicit offline `DATASET` source), **exports** (PNG of the active pane at 1x/2x with or
> without drawings via the WIC `ImageCodec`, CSV of bars + study values, workspace JSON export
> and Replace/Merge import with a confirmation modal), background persistence/autosave on a
> worker thread, hidden-pane persistence, lossless high-contrast theme round trip, local-only
> crash/error logs, Settings (including swarm and export defaults), command palette, About,
> headless tests, CPU goldens and `ochart --smoke`. **Pending Phase B2:** alert delivery UI and
> the app-side DPAPI-backed `SecretStore`, replay UI, live venue feeds, the Windows UI Automation
> provider, keyboard chart crosshair navigation, an in-app shortcuts screen, per-drawing style
> editing beyond the default colour/width, and arbitrary saved layouts beyond the four presets.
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
| `ochart --help` | Prints usage for the GUI, smoke mode, `fetch` and `spike-a`. |
| `ochart fetch [OPTIONS]` | M0 placeholder fetcher: prints closed demo bars plus one forming row as CSV (`--bars 0` prints only the header). |
| `ochart spike-a [OPTIONS]` | M0 100k-candle Direct3D 11 feasibility renderer (kept intact; `--benchmark`, `--simulate-device-loss-at`). |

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
and opens the shell offline (this build performs **no network access**) with:

- **Active pane:** `DEMO:BTCUSD 1m` with 20,000 deterministic synthetic closed 1m bars ending
  at 2026-01-01T00:00:00Z (synthetic demo data, not market data; the demo feed publishes closed
  history only). Panes load on the named background worker `ochart-data`; the pane body shows a
  loading state until history arrives, then candles with volume lane, major/minor grid,
  price/time axes, last-price line and tag, and crosshair. Wheel zoom and drag pan explore the
  history.
- **Watchlist** on the left: `BTCUSD`, `ETHUSD`, `SOLUSD` with synthetic last price and signed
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

### Top bar

- **OChart** brand, **Symbol search** field, **Symbol** dropdown (filtered demo symbols) and
  **Timeframe** dropdown (`1m`, `5m`, `15m`, `30m`, `1h`, `4h`, `1d`, `1w`) for the active
  pane.
- **Indicator** menu: lists the nine built-in studies with their placement (Overlay / Own pane);
  choosing one adds it to the active pane immediately.
- **Layout** menu: single, 2 vertical, 2 horizontal, 4 grid with checkmarks and shortcut hints.
- Icon buttons (with tooltips and accessible names): **Replay** and **Alerts** (placeholders for
  the Phase B2 update), **Studies** (opens the Studies panel), **Export and import** (opens the
  Export and import dialog), **Command palette** (`Ctrl+K`) and **Settings** (`Ctrl+,`). The top
  bar is compacted so it fits the 1024 px minimum window width.

### Watchlist

- Header shows the symbol count; candidate dropdown with **Add** and a **Remove** icon button
  (enabled when the active symbol is listed).
- Clicking a row opens that demo symbol in the active pane and loads its history on the worker.
  Rows show symbol, synthetic last price and signed percent change.
- Remove shows a toast with **Undo**; adding and removing are undoable.
- An empty watchlist shows an empty state. Toggle the column with `Ctrl+B`.

### Chart panes

Each pane renders the engine display list: candles, volume lane, grid, price and time axes,
last-price line and tag, study overlays/own-pane sub-plots, drawings, crosshair and selection
handles. The pane header shows symbol, venue + timeframe, the OHLC + percent readout for the
hovered bar (or last bar) and, when not `LIVE`, the feed state chip. The chart body also shows
a crosshair-aware **study legend** (top-left): one line per study with its plot values at the
hovered bar, `--` during warmup/NaN, `calculating...` while computing and `error` if a study
failed - stale values are never shown.

Pane states are explicit: **Loading** ("Loading history..." or "Loading dataset 'name'..."),
**Loaded**, **Error** ("Couldn't load <symbol>" + reason + **Retry**) and **Empty** ("No bars
for this range" + **Retry**). A dataset pane shows its source as `DATASET <name>` and the
status strip chip shows `OFFLINE` (local cached bars, never live).

Interactions: pointer move for the crosshair; wheel zooms time; `Ctrl`+wheel zooms the price
axis; left-drag on empty plot pans with the Select tool; clicking a pane header or body
activates it. `Ctrl+=` / `Ctrl+-` zoom and `Ctrl+0` resets the active pane. Chart panes are
not UI Automation widgets in this build (pane headers, legend text and dialogs are).

### Right tool rail

- **TOOL** code (`SEL`, `TL`, `RAY`, `HL`, `VL`, `BOX`, `FIB`, `TXT`, `MEA`) and nine tool
  buttons: **Select** plus **Trend line**, **Ray**, **Horizontal line**, **Vertical line**,
  **Rectangle**, **Fibonacci**, **Text** and **Measure**.
- **MAG** toggle (magnet snap to nearest OHLC for drawing anchors and the crosshair), **HIDE**
  and **LOCK** switches (hide/lock all drawings in every pane), **Undo**, **Redo** and
  **Delete** (removes the selected drawing(s)).

### Bottom status strip

- **Feed chip:** six explicit states (`LIVE`, `RECONNECTING`, `STALE`, `DELAYED`, `OFFLINE`,
  `REPLAY`), each with a distinct glyph, label, colour and description. The demo feed reports
  `LIVE`; a pane showing a local dataset reports `OFFLINE`; the other states are wired in the
  shell for the Phase B2 live feeds and replay.
- Active pane `VENUE SYMBOL TF` (or `DATASET name 1m`), study count, timezone dropdown (bundled
  IANA zones; view-only - stored timestamps always stay UTC epoch milliseconds), delay/last-bar
  text, clock, `Swarm: on/off`, autosave state (`Autosave: Saved` / `Saving...` / `Failed`),
  background job count and the `Recovered` button when a notice is active.
- The strip is 32 DIP tall (design token 24) so the 28 DIP dropdown is not clipped.

## 4. Symbols, watchlists and timeframes

- **Symbols:** the demo universe is the eight demo symbols above; picking one opens it in the
  active pane and loads deterministic history on the background worker. Switching symbol,
  timeframe, layout or watchlist membership is undoable (`Ctrl+Z`/`Ctrl+Y`; 200 edits
  retained) and autosaved.
- **Timeframes:** `1m`, `5m`, `15m`, `30m`, `1h`, `4h`, `1d`, `1w` from the top-bar
  dropdown. Stored timestamps are UTC epoch milliseconds. In this build the demo feed serves
  closed history only (the demo generator has no continuous forming bar); a provisional forming
  bar arrives with the Phase B2 live venue feeds.
- **Venues (Phase B2):** wave-1 keyless venues (Binance, Bybit, OKX, Coinbase, Kraken,
  Hyperliquid, Deribit) are merged in `ochart-adapters` and listed in About with terms class and
  snapshot date, but are **not connected** in this build. See [docs/adapters.md](adapters.md) and
  [docs/data-sources.md](data-sources.md).

## 5. Navigating charts

- **Mouse:** pointer move shows the crosshair and updates the pane OHLC readout and study legend;
  wheel zooms time; `Ctrl`+wheel zooms the price axis; left-drag on empty plot pans with the
  Select tool.
- **Keyboard:** `Ctrl+=` zoom in, `Ctrl+-` zoom out, `Ctrl+0` reset view, `Esc` cancels a
  pending drawing preview / interaction and returns to Select. Keyboard chart crosshair
  navigation is still a follow-up ([docs/accessibility.md](accessibility.md)).
- The engine supports linear and logarithmic price scales, auto-fit and manual price zoom;
  candles never rely on colour alone (hollow up candles, solid down candles, doji ticks).

## 6. Layouts and panes

- Four presets: single pane, 2 vertical, 2 horizontal and 4 grid, from the **Layout** menu or
  `Ctrl+Shift+1..4`. Multi-pane layouts have draggable splitters; newly visible panes load their
  history on the background worker.
- Each pane keeps its own symbol, timeframe, dataset source, engine chart, studies and drawings
  plus the active-pane highlight; the active pane drives the top-bar controls, tool rail and
  status strip.
- **All four pane slots persist** (symbol, timeframe, dataset source, studies and drawings),
  including slots hidden by the current layout; they are restored on restart and shown again when
  a larger layout is selected.
- Saved arbitrary layouts with custom names, more than four panes and per-pane study stacks are
  a later follow-up (the workspace schema supports up to 64 layouts of up to 32 panes).

## 7. Studies (indicators)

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
- **Incremental updates:** appending a newly closed bar to a loaded pane updates studies through
  the runtime's incremental path (the API used by the upcoming live feeds; covered by tests
  asserting incremental output equals a full batch).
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

The right-hand tool rail offers Select plus eight drawing tools: **Trend line**, **Ray**,
**Horizontal line**, **Vertical line**, **Rectangle**, **Fibonacci retracement** (levels 0,
0.236, 0.382, 0.5, 0.618, 0.786, 1 with price labels), **Text** and **Measure**.

- **Create:** choose a tool (rail button or palette `tool.<id>`), then click one point for
  horizontal/vertical line and Text, or two points for the two-click tools (trend line, ray,
  rectangle, Fibonacci, measure). Two-click tools arm a pending preview; `Shift` constrains
  trend line/ray angles to 45° steps; magnet snap (rail **MAG** or Settings) snaps anchors and
  the crosshair to the nearest bar OHLC values. Text opens a text dialog (up to 512 bytes of UTF-8;
  empty text renders a placeholder). After placing a drawing the tool returns to Select; `Esc`
  cancels a pending preview and returns to Select.
- **Select:** click a drawing (or its handle) with Select; its anchor handles (8×8 squares) are
  drawn. `Ctrl`+click toggles drawings in a multi-selection without starting a drag.
- **Move / resize:** drag a drawing body to move it (with several drawings selected, all
  unlocked selected drawings move by the same data-space displacement); drag an anchor handle to
  resize. Each drag is one undo step.
- **Clipboard / duplicate / delete:** `Ctrl+C`, `Ctrl+X`, `Ctrl+V` (paste into the active pane,
  shifted one bar later), `Ctrl+D` duplicate (one bar later, unlocked), `Delete` or the rail
  Delete button. Also in the palette: copy/cut/paste/duplicate/delete.
- **Lock / hide:** `Ctrl+L` locks or unlocks the selection (locked drawings render normally but
  ignore hit-testing and cannot be edited); palette `drawing.unlock_all` unlocks the pane.
  `drawing.hide` hides the selected drawings and clears the selection; `drawing.show_all`
  shows them again. The rail **HIDE** / **LOCK** switches act on all drawings in every pane.
- **Z-order:** `Ctrl+Shift+]` bring to front, `Ctrl+Shift+[` send to back; palette
  `drawing.raise` / `drawing.lower` step one place.
- **Text:** `F2` (or palette `drawing.edit_text`) edits the selected Text drawing; applying is
  an undoable edit.
- **Data space and persistence:** anchors are stored as UTC epoch milliseconds + price (never
  pixels) in `WorkspaceDocument.drawings` bound to the pane slot and layout; drawings survive
  pan, zoom, scale changes, DPI changes and restart. Engine drawings are written with colour
  (default blue RGBA 59,130,246,255) and line width; prices are rounded to four decimals on save
  so stored JSON floats stay checksum-stable. Other storage DTO style fields (fill, dashed/dotted
  line style, show-labels) are reset to defaults because the engine style does not use them yet.
- **Validation:** invalid/corrupt saved drawing records (unknown tool, wrong anchor count,
  non-finite price) are skipped on load/import with a visible notice banner, a `Recovered`
  status button and a Details dialog listing each skipped record; valid drawings in the same
  document still load. Undo history covers drawings and studies together (200 steps).
- Drawings belong to the pane slot they were created on; multi-pane layouts show each pane's own
  drawing set. Per-drawing colour/width/style editors are a later addition.

## 9. Alerts and webhooks (Phase B2)

The **Alerts** icon button still opens a placeholder dialog explaining that alert delivery
arrives in the next Phase B2 update. The merged `ochart-alerts` engine, SSRF rules, signing,
retries, redacted delivery log and the alert/webhook architecture are documented in
[docs/alerts.md](alerts.md); the app-side rule editor, automatic closed-bar evaluation,
notifications/beep and DPAPI-backed secret store wiring are **not implemented yet**. The
Settings "Alert sound" and "Allow local/private webhook endpoints" switches are persisted but do
not drive delivery in this build.

## 10. Replay (Phase B2)

The Replay icon button shows an informational toast; replay playback, the replay bar,
play/pause/step, speeds (1x/2x/5x/10x/50x), jump-to-date, buffering state and the `REPLAY`
chrome are **not wired** in this build. The leak-free replay core is merged in `ochart-replay`
([docs/engine.md](engine.md) section 9).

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

`Ctrl+,` or the gear icon opens **Settings**; changes apply immediately, persist through the
background persistence worker, and **Done** or `Esc` closes the dialog:

| Control | What it does |
|---|---|
| Theme | Dark / Light / High contrast. `Ctrl+Shift+T` toggles dark/light (from high contrast it returns to dark); the palette offers all three. |
| Display timezone | Same list as the status-strip dropdown; applies to axes, legend/readouts and clock immediately (view-only). |
| Magnet snap | Snaps drawing anchors and crosshair price to OHLC values (same as the rail `MAG` toggle). |
| Reduce motion | Stops the toolkit's rotating busy spinner and disables motion. |
| Alert sound / local/private webhook endpoints | Persisted toggles reserved for the Phase B2 alert delivery wiring. |
| Compute swarm: concurrency (1-16 workers) and work budget (100-1,000,000 units) | Passed to `SwarmConfig` whenever studies run through the compute swarm or a comparison runs. |
| Run studies with the compute swarm | Off: incremental `IndicatorRuntime` on the study worker. On: `ComputeSwarm` for study batches. Toggling immediately recomputes studies on loaded panes through the newly selected path. |
| Export defaults: PNG at 2x resolution, PNG includes drawings | Initial values used by the Export and import dialog and the `export.png` command. |

## 14. Keyboard shortcuts

The complete, verified map is in **[docs/shortcuts.md](shortcuts.md)**. Most used:

| Shortcut | Action |
|---|---|
| `Ctrl+K` | Command palette (toolkit built-in; type to filter commands, `Up/Down`, `Enter` to run, `Esc` to close) |
| `Ctrl+O` | Import data... |
| `Ctrl+Shift+E` | Export and import dialog |
| `Ctrl+,` | Open Settings |
| `F1` | About OChart (version, licences, adapter notices, **Copy diagnostics**) |
| `Ctrl+S` | Enqueue workspace snapshot (background worker; status strip shows Saving... then **Workspace saved**) |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo view, drawing and study edits (200 steps) |
| `Ctrl+Shift+T` | Toggle dark / light theme |
| `Ctrl+B` | Toggle watchlist |
| `Ctrl+Shift+1`..`4` | Layout: single pane, 2 vertical, 2 horizontal, 4-pane grid |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Zoom in / zoom out / reset active chart view |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` / `Ctrl+D` | Drawing copy / cut / paste / duplicate |
| `Delete` / `F2` / `Ctrl+L` | Delete drawing(s) / edit text drawing / lock-unlock selection |
| `Ctrl+Shift+]` / `Ctrl+Shift+[` | Bring drawings to front / send to back |
| `Esc` | Toolkit built-in: close palette/dropdown/menu/modal, revert a focused field first, or cancel a pending chart drawing preview and return to Select; never exits the app |
| `Alt+F4` / window close | Exit (pending changes flushed to a snapshot by the persistence worker) |

Single-key character shortcuts are suppressed while a text or numeric field is focused; a modal
suppresses global app shortcuts while open. Alerts/replay shortcuts remain reserved for Phase
B2.

## 15. Where your data lives

| Path (under `%LOCALAPPDATA%\OChart`) | Contents |
|---|---|
| `workspace\workspace.json` | Current checksummed workspace snapshot (preferences, watchlist, layouts with **all four pane slots**, studies, drawings, alert rules, dataset metadata) |
| `workspace\workspace.json.bak` | Previous good snapshot, rotated on every snapshot |
| `workspace\journal.jsonl` | Append-only journal of saved documents since the snapshot; replayed on start |
| `workspace\app-prefs.conf` | UI sidecar written atomically (temp file, `sync_all`, rename) by the persistence worker: `theme` (`dark`/`light`/`high_contrast`), reduced motion, alert sound, local webhook opt-in, swarm workers/budget, `study_swarm`, `export_scale_2x`, `export_include_drawings` and watchlist visibility |
| `workspace\workspace.corrupt.<n>.json` | Quarantined corrupt files, preserved and never deleted |
| `workspace\*.tmp` | Temporary files left by a crash; removed with a warning on next start |
| `datasets\<name>.ochb` + `<name>.meta.json` | Imported datasets (checksummed columnar bars + metadata) |
| `logs\crash-YYYYMMDD-HHMMSS-mmm.log` | Local crash logs written by the panic hook (UTC timestamp, version, thread, panic location and sanitized message) |
| `logs\errors.log` | Local non-fatal error lines (for example a GUI startup failure), sanitized |

- **Saved:** theme, display timezone, magnet snap, watchlist symbols, active layout mode, active
  pane, all four pane symbols/timeframes/dataset sources, studies with scalar settings, drawings
  (time/price anchors, tool, colour/width, text, lock/visibility, z-order) and the sidecar
  values listed above.
- **Background persistence:** workspace saves (`save_document`), snapshots (`snapshot`) and
  sidecar writes run on the dedicated `ochart-persist` worker thread through a channel; the UI
  thread only enqueues requests and drains acknowledgements. Edits are autosaved after a 250 ms
  debounce and snapshotted every 30 seconds while editing, on `Ctrl+S`, and on exit. The undo
  stack retains 200 edits.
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

- **This build is offline:** the demo workspace and CSV/JSON import use only local synthetic
  data; no network connection is made. Wave-1 keyless venue adapters (Binance, Bybit, OKX,
  Coinbase, Kraken, Hyperliquid, Deribit) are merged in `ochart-adapters` and listed in About,
  but are not connected in the shell yet; live feeds arrive with Phase B2.
- **Keyless public feeds (Phase B2):** no API key, account or OChart server; connections will go
  directly from your PC to public endpoints. Keyless does not mean licence-free: data is for
  your private local use only, provider terms and attribution apply, and OChart does not
  redistribute market data. Re-check [docs/data-sources.md](data-sources.md).
- **Offline and explicit states:** the demo source, local datasets and CSV/JSON import work with
  no network. A pane showing a local dataset is explicitly labelled `DATASET` and `OFFLINE`.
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
| Clicking **Replay** or **Alerts** shows a placeholder / notice | Expected in this build: alert delivery and replay UI are Phase B2. Their engine crates are merged and tested at crate level. |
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

## 18. Pending Phase B2 and follow-ups

- **Alerts and webhooks:** rule editor/panel, automatic closed-bar evaluation in the app, native
  notifications/sound, webhook delivery with the DPAPI-backed `SecretStore`, redacted delivery
  history, and an alert level line on charts.
- **Replay UI:** replay bar, play/pause/step, speeds 1x/2x/5x/10x/50x, jump to date, buffering
  state, `REPLAY` chrome, cursor-bounded bars for charts/studies/alerts.
- **Live feeds:** connect the wave-1 keyless adapters, live/forming updates with closed-bar
  replacement, backfill, explicit `RECONNECTING`/`STALE`/`DELAYED` states and per-pane errors;
  wire append-closed-bar updates into studies (the incremental path is already in place).
- **Studies/drawings follow-ups:** per-drawing colour/width/fill/text style editor UI, own-pane
  title formatting (currently the engine renders the study instance id as the sub-plot title),
  storing the full storage drawing style DTO fields, study visibility toggles in the panel.
- **Import/export follow-ups:** dataset metadata records in the exported workspace document,
  100k-row import progress reporting, and native DirectWrite text in exported PNGs.
- **Accessibility:** Windows UI Automation provider bridge, keyboard chart crosshair navigation,
  in-app shortcuts screen ([docs/accessibility.md](accessibility.md)).
- **Verification:** clean Windows 10/11 VM installer/uninstall checks, UIA/Narrator checks,
  release benchmark re-run ([docs/testing.md](testing.md)).
