# OChart user guide (Phase A app shell)

> Status: Phase A desktop shell of issue #23 (native app, demo chart, UI shell, command stack,
> workspace persistence, headless harness and real GPU smoke). Phase B adds drawings persistence
> and full editing, studies, alerts, replay and live venue feeds; placeholders in this build say
> so explicitly. All examples and numbers below describe what this build actually does.

## 1. Launching

| Command | What it does |
|---|---|
| `ochart` (no arguments) | Opens the native Windows window (WindowsWindow + Direct3D 11 swap chain, vsync present) and runs the OChart shell against your local app data (`%LOCALAPPDATA%\OChart`). |
| `ochart --smoke [--frames N] [--screenshot <png>] [--size WxH]` | Opens the real window, waits for the deterministic demo data, renders `N` frames (default 30), optionally saves the last frame as PNG, prints a marker line starting with `OCHART_SMOKE_OK frames=30 size=1440x900 ...` and exits 0. |
| `ochart --version` | Prints `OChart <version>`. |
| `ochart --help` | Prints usage for the GUI, smoke mode, `fetch` and `spike-a`. |
| `ochart fetch [OPTIONS]` | M0 placeholder fetcher: prints closed demo bars plus one forming row as CSV. |
| `ochart spike-a [OPTIONS]` | M0 100k-candle Direct3D 11 feasibility renderer (kept intact). |

The window runs at per-monitor DPI: layout uses logical DIPs scaled by the window DPI and chart
canvas geometry is physical pixels. Resize, DPI changes, minimize/restore, focus loss and close
are handled; a lost Direct3D device is recovered in place (device recreated and the text cache
cleared). `Esc` cancels a pending drawing/palette/dialog and never exits the app; close the window
or use `Alt+F4` to exit (pending changes are flushed to a snapshot on exit).

The window's graphics path is `ochart-ui` -> `ochart-render` display-list interpreter ->
`D3d11Backend` (present with vsync). Text is measured and painted with DirectWrite when available,
falling back to the deterministic built-in bitmap rasterizer. The same display list can be
rasterized on the CPU for goldens and headless tests.

## 2. First launch: the demo workspace

On first launch OChart creates a clean workspace store in `%LOCALAPPDATA%\OChart\workspace` and
opens the shell with:

- **Active pane**: `DEMO:BTCUSD 1m` with 20,000 deterministic synthetic closed 1m bars ending
  at 2026-01-01T00:00:00Z (synthetic demo data, not market data; the demo feed publishes closed
  history only). Panes load on a named background worker (`ochart-data`); the pane body shows a loading
  state until its history arrives and the chart shows candles with volume, grid, price/time axes,
  last-price tag and crosshair. The default view shows the most recent bars at a 7 DIP bar width
  in the last ~200-bar window; wheel zoom/drag pan explore the full history.
- **Watchlist** on the left: `BTCUSD`, `ETHUSD`, `SOLUSD` with synthetic last price and percent
  change sampled from the same deterministic demo series a pane loads (so the quote matches the
  pane's last close). The list is virtualized (only visible + 4 overscan rows are realized; 28
  DIP rows).
- **Layout**: single pane. Use the top-bar **Layout** menu or `Ctrl+Shift+1..4` for single,
  2 vertical, 2 horizontal or 4-pane grid. Other panes default to ETHUSD, SOLUSD and XRPUSD 1m.
  Each pane has its own engine chart and active-pane highlight (accent bar + selected header).
- **Theme**: dark by default (light and high-contrast dark are available).
- **Status strip**: feed state chip (glyph + explicit text label + colour), active venue/symbol/
  timeframe, display timezone selector, data delay/last-bar text, wall clock in the display
  timezone, autosave status and job count, plus a `Recovered` button when the workspace was
  repaired on open.

Everything in the demo path works offline; no network access is performed in Phase A.

## 3. Shell tour

### Top bar

- **OChart** brand.
- **Symbol search** text field + **Symbol** dropdown: the dropdown lists demo symbols
  (`BTCUSD`, `ETHUSD`, `SOLUSD`, `XRPUSD`, `ADAUSD`, `DOGEUSD`, `BNBUSD`, `LTCUSD`) filtered by
  the text you type in the search field (case-insensitive substring). Picking a symbol opens it
  in the active pane; pressing `Enter` in the search field opens the first match and clears the
  filter.
- **Timeframe** dropdown: `1m`, `5m`, `15m`, `30m`, `1h`, `4h`, `1d`, `1w` for the active pane.
- **Indicator** menu: lists the nine built-in studies planned for Phase B (SMA, EMA, VWAP,
  Bollinger Bands, RSI, MACD, ATR, Stochastic, Volume) with their placement. Selecting one in
  this build shows an informational toast that studies arrive in the next update.
- **Layout** menu: single, 2 vertical, 2 horizontal, 4 grid with checkmarks and shortcut hints.
- **Replay** and **Alerts** buttons: visible placeholders. Replay shows an informational toast;
  Alerts opens a dialog explaining that bar-close alerts and signed webhooks arrive in Phase B.
- **Command palette** (magnifier) and **Settings** (gear) icon buttons; the palette is also
  `Ctrl+K`.

### Watchlist

- Header shows the symbol count. The row below holds a candidate **dropdown** (demo symbols not
  yet in the list) with **Add**, and a **Remove** icon button enabled when the active pane's
  symbol is in the list.
- Clicking a row (or focusing the list and using `Up`/`Down`/`Enter`) selects the symbol and
  opens it in the active pane; its dataset loads on the worker.
- Rows show symbol, synthetic last price (2 decimals) and signed percent change coloured by
  direction (+ green / - red / 0 neutral; text is always signed, never colour alone).
- Remove shows a toast with **Undo**; adding/removing is undoable with `Ctrl+Z`/`Ctrl+Y`.
- Empty watchlist shows an empty state ("No symbols yet").
- Toggle the column with `Ctrl+B`.

### Chart panes

Each pane renders the engine's display list: candles, volume lane, major/minor grid, price and
time axes (time axis on the bottom-most pane), last-price line and tag, active-pane outline,
drawings and the crosshair with axis tags. The pane header shows the symbol (bold when active),
venue + timeframe, and the OHLC + percent readout for the hovered crosshair bar (or last bar);
when the crosshair leaves, the readout returns to the last bar. The header also shows the feed
state chip when the feed state is not `LIVE`.

Pane states are explicit:

- **Loading**: "Loading history..." empty state explaining background generation.
- **Loaded**: chart.
- **Error**: "Couldn't load <symbol>" with reason and a **Retry** button (see diagnostics/test
  hooks; Phase B wires real feed errors).
- **Empty**: "No bars for this range" with **Retry**.

Interactions: move the pointer for the crosshair; wheel to zoom time; `Ctrl`+wheel to zoom price;
drag with the Select tool to pan; click a pane header or body to make it the active pane.
Chart panes are not UI widgets in the accessibility tree in Phase A; the semantic shell, pane
headers, status strip and all dialogs are.

### Right tool rail

- Current tool code (`SEL`, `TL`, `RAY`, `HL`, `VL`, `BOX`, `FIB`, `TXT`, `MEA`) under the **TOOL**
  label.
- Nine tool buttons (Select + Trend line, Ray, Horizontal line, Vertical line, Rectangle,
  Fibonacci, Text, Measure) with descriptive tooltips. Clicking a tool arms it on the active
  pane; two-click tools place a drawing with two plot clicks (Shift constrains line/ray angles to
  45 degrees) and return to Select after placing a drawing. `Esc` cancels a pending preview and
  returns to Select. `Delete` removes the selected drawing.
- **MAG** toggle: magnet snap (also in Settings; snaps drawing anchors and crosshair price to
  OHLC values).
- **HIDE** / **LOCK** toggles: hide or lock all drawings in every pane.
- **Undo** / **Redo** icon buttons (disabled with empty history) and **Delete**.

Phase A drawings are session-only engine drawings on each pane's chart (not yet persisted or
fully editable with handle drags, multi-select, copy/paste or text input); full drawing behavior
and data-space workspace persistence arrive with Phase B. The selection handles, delete and
hide/lock toggles already work.

### Bottom status strip

- **Feed chip**: distinct glyph + uppercase label for exactly six states: `LIVE`,
  `RECONNECTING`, `STALE`, `DELAYED`, `OFFLINE`, `REPLAY`, each with its own colour
  (`theme.feed.*`) and description in the pane header chip. The demo feed reports `LIVE`.
- Active pane `VENUE SYMBOL TF`.
- **Timezone** dropdown listing every bundled IANA zone from `ochart_core::civil::TimeZone::available`;
  changing it immediately re-renders axes, status clock and readouts. Timezones are view-only:
  stored timestamps always remain UTC epoch milliseconds.
- Delay/last-bar text and a wall clock in the display timezone.
- Autosave state (`Autosave: Saved` / `Saving...` / `Failed`), pending job count (`N jobs`), and
  the `Recovered` button when a recovery notice is active.
- The strip is 32 DIP tall instead of the design token's 24 DIP so the 28 DIP dropdown control
  is not clipped (documented deviation until the toolkit offers a compact select).

## 4. Dialogs, palette and toasts

- **Command palette (`Ctrl+K`)**: built-in overlay listing every registered command with
  shortcut hints. Type to fuzzy-filter, `Up`/`Down`/`PageUp`/`PageDown` to move, `Enter` to run,
  `Esc` to close. Examples: `About OChart`, `Theme: High contrast`, `Layout: 4 panes grid`,
  `Import data...`, `Save workspace snapshot`, `Undo`.
- **Settings**: theme (Dark / Light / High contrast), display timezone, magnet snap, reduce
  motion, alert sound toggle, local/private webhook opt-in, and placeholder compute-swarm
  concurrency (1-16 workers) and work budget (100-1,000,000 units). Changes apply immediately and
  are saved with the workspace; the **Done** button or `Esc` closes the dialog.
- **Import data**: enter or browse a CSV/JSON OHLCV file path, choose Auto/CSV/JSON, name the
  dataset, then **Import**. The import runs on the background worker (`ochart_data::import_reader`)
  and the dataset is saved with `save_imported_dataset` as `.ochb` + metadata under
  `%LOCALAPPDATA%\OChart\datasets` (headless tests use their temp root). The result phase shows
  bars imported, rows read, duplicates removed, skipped rows and the first skipped-row details,
  or the error message. **Cancel** during a run cancels the cooperative token; **Import more**
  returns to the form. Completion/failure also raises a toast. The dialog opens with focus in the
  file path field, so the first `Esc` cancels that field and a second `Esc` closes the dialog.
  In the headless test harness the
  **Browse...** button reports that the native dialog is unavailable; the windowed app opens the
  Windows file dialog.
- **About**: product name and version from the workspace manifest (`0.0.0` in this build),
  license summary (AGPL-3.0-only application and non-reusable crates, Apache-2.0 reusable
  crates), the keyless local-use data notice, the registered wave-1 adapters (Binance, Bybit,
  OKX, Coinbase, Kraken, Hyperliquid, Deribit) with terms class and terms snapshot date, current
  renderer/theme, and **Copy diagnostics** (version, renderer, theme, timezone, DPI, viewport,
  layout, active pane, schema version; no secrets, paths or market data).
- **Alerts** placeholder dialog and **Replay** placeholder toast.
- **Toasts** appear bottom-right (max 3 visible): info/success/warning dismiss after 5 seconds,
  errors persist until **Dismiss**; the watchlist-remove toast offers **Undo**.

## 5. Persistence and recovery

The workspace is stored through `ochart-storage`'s `WorkspaceStore` in the workspace directory
(`workspace.json` snapshot, `workspace.json.bak` backup, `journal.jsonl` append-only journal):

- **Autosaved**: theme, display timezone, magnet snap, watchlist symbols, active layout mode,
  active pane, every pane's symbol and timeframe, plus the Phase A UI preferences sidecar
  `app-prefs.conf` in the same directory (high-contrast theme selection, reduced motion, alert
  sound, local webhook opt-in, swarm concurrency/budget, watchlist visibility).
- **When**: view edits are debounced 250 ms into the journal; a full snapshot is written every
  30 seconds while editing, on `Ctrl+S`, and on exit.
- **Restore**: startup restores them before loading pane data; restoring a 4-pane layout reloads
  all visible panes on the worker.
- **Recovery**: if the snapshot is corrupt the store restores the backup, discards incomplete
  journal tails, preserves corrupt files as `workspace.corrupt.<n>.json` and never deletes user
  data. OChart shows a visible inline recovery banner ("Workspace recovered: ...") with
  **Details** (a dialog listing the store's warnings and preserved files) and **Dismiss**, plus a
  `Recovered` button in the status strip. A clean open shows no notice.

## 6. What is not in Phase A (Phase B and later)

- **Studies**: the Indicator menu lists the nine built-in studies but adding, removing, settings
  editing, own-pane plots, legend values and the compute swarm are Phase B. The swarm settings
  in Settings are persisted placeholders only.
- **Alerts**: rule editing, bar-close evaluation, persisted dedupe, native notifications, sound
  and signed webhook delivery are Phase B; the Alerts button opens a placeholder dialog.
- **Replay**: the Replay button shows a placeholder toast; cursor/scheduler playback, buffering
  and replay chrome arrive in Phase B.
- **Live feeds**: Phase A uses the deterministic `DEMO` venue on a background worker. Wave-1
  keyless venue adapters (Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit) are
  listed in About but not connected yet; the six feed states are wired in the shell for them.
- **Drawings**: creation of the 8 tools, selection handles, delete, magnet and hide/lock work in
  session; persistence of drawings to the workspace, multi-select, move/resize, duplicate,
  copy/paste, text entry, z-order and undo/redo integration are Phase B.
- **Imports**: importing and saving datasets works; opening an imported dataset in a chart,
  column mapping, preview, unit override and progress reporting are Phase B.
- **Exports**: PNG/CSV/workspace export and workspace import merge/replace are Phase B.
- **Accessibility**: the semantics tree covers the toolkit widgets; a Windows UI Automation
  provider, keyboard chart crosshair navigation and the in-app shortcuts screen are follow-ups.

## 7. Diagnostics and headless testing

Headless tests construct `App` with `AppOptions::headless(temp_root)`, feed synthetic
`InputEvent` slices to `App::frame(events, now_ms, &mut text)` (or call `App::tick(now_ms)`
between frames), and render the returned `UiOutput` display list on the CPU with
`BitmapTextRasterizer`. Data work (demo history, quote sampling, imports) always runs on the
`ochart-data` worker thread; tests inject a `BlockingProbe` work hook to prove the work hook is
only ever called off the UI thread.

Nine committed golden images under `apps/ochart/tests/goldens/` cover the dark shell, light
theme, high contrast, command palette, Settings dialog, Import dialog, 4-pane grid, pane error
state and a selected drawing with handles. Compare runs decode the PNGs through the Windows WIC
codec and compare pixels; regenerate intentionally with
`OCHART_BLESS_GOLDENS=1 cargo test -p ochart --test goldens` and inspect every changed image.

The `--smoke` command exercises the real Windows window, Direct3D 11 backend, display-list
interpreter and readback screenshot path, printing `OCHART_SMOKE_OK frames=30 size=1440x900
bars=20000 ...` on success.
