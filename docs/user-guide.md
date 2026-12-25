# OChart user guide

> **Status (2026-12-26, `0.1.0-beta.1` development branch):** this guide describes the merged **Phase A native app shell** (issue #23 part 1, PR #44) together with the merged engine, data, indicator, storage, alert and replay crates. **Implemented and usable in this build:** the native Windows window and Direct3D 11 shell, the demo workspace and chart, watchlist, 1/2/4-pane layouts, timeframes, the nine-tool drawing rail (session drawings: create, select, delete, magnet, hide/lock), Settings, command palette, Import dialog (CSV/JSON to a `.ochb` dataset on the background worker), workspace persistence/autosave/recovery, dark/light/high-contrast themes, display timezone switching, About/diagnostics, headless + golden tests and `ochart --smoke`. **Pending Phase B (issue #23):** studies UI, full drawing editing and persistence, alert delivery UI and engine wiring, replay UI, live venue feeds, importing datasets into charts (column mapping/preview/unit override/progress), exports (PNG/CSV/workspace) and workspace import, the Windows UI Automation provider, keyboard chart crosshair navigation, the in-app shortcuts screen, and the app-side DPAPI-backed `SecretStore` + crash-log wiring. Sections below describe Phase A behaviour as shipped; target behaviour for later phases is marked **(Phase B)**. The implemented keyboard map lives in [docs/shortcuts.md](shortcuts.md); the design-spec map in [docs/accessibility.md](accessibility.md) remains the Phase B reference.
>
> OChart is a local-first native charting workstation for Windows 10 and Windows 11 (x64). It needs no account, no server, no browser engine and no API key. It is not affiliated with TradingView. Nothing in OChart is investment advice.

## 1. Installing and running

### Installer

`ochart-<version>-windows-x64-setup.exe` installs OChart **per user** without administrator rights:

- Default install folder: `%LOCALAPPDATA%\Programs\OChart`.
- A Start Menu shortcut is created under **OChart** (`OChart`), with a registered uninstaller and an optional desktop icon (unchecked by default).
- The installer bundles `ochart.exe`, `README.md`, `CHANGELOG.md`, `LICENSE.txt`, `LICENSE-APACHE.txt` and `THIRD-PARTY-NOTICES.md`.
- **Upgrading:** install a newer setup over the old one; the installer reuses the same application id and replaces the program files. Your data is kept.
- **Uninstalling:** use Windows Settings > Apps > OChart (or the Start Menu uninstaller). Program files are removed. Your data lives in `%LOCALAPPDATA%\OChart` and is **kept by default**: the interactive uninstaller asks whether to also delete it (default **No**); silent uninstall (`unins000.exe /SILENT`) never deletes user data.

### Portable zip

`ochart-<version>-windows-x64-portable.zip` extracts to a folder of your choice (including a USB drive) and runs `ochart.exe` with no installation and no registry changes. Keep the folder together so the licence and notice files travel with the executable.

### Requirements, files and verification

- Windows 10 (22H2) or Windows 11, x64. Per-monitor DPI v2, Windows 10/11 compatibility and UTF-8 code page are declared in the embedded manifest. No separate runtime is needed (no .NET, WebView2 or Visual C++ redistributable); `ochart.exe` imports only Windows inbox DLLs (kernel32, user32, gdi32, d3d11, d3dcompiler_47, dwrite, oleaut32, bcryptprimitives, UCRT).
- Verify downloads against `SHA256SUMS.txt` (SHA-256 of the zip and the installer):

  ```powershell
  Get-FileHash .\ochart-0.1.0-beta.1-windows-x64-portable.zip -Algorithm SHA256
  Get-Content .\SHA256SUMS.txt
  ```

- Your data is stored per user in `%LOCALAPPDATA%\OChart` (see section 15), separate from the program folder. If installed together from source, `ochart --version` prints `OChart 0.1.0-beta.1`.

### Command line

| Command | What it does |
|---|---|
| `ochart` (no arguments) | Opens the native Windows window (Win32 window + Direct3D 11 flip-model swap chain, vsync present) and runs the OChart shell against `%LOCALAPPDATA%\OChart`. |
| `ochart --smoke [--frames N] [--screenshot <png>] [--size WxH]` | Opens the real window, waits for the deterministic demo data, renders `N` frames (default 30), optionally saves the last frame as PNG, prints a marker line starting with `OCHART_SMOKE_OK frames=30 size=1440x900 ...` and exits 0. Used by the packaging smoke test. |
| `ochart --version` | Prints `OChart <version>` (`0.1.0-beta.1`). |
| `ochart --help` | Prints usage for the GUI, smoke mode, `fetch` and `spike-a`. |
| `ochart fetch [OPTIONS]` | M0 placeholder fetcher: prints closed demo bars plus one forming row as CSV (`--bars 0` prints only the header). |
| `ochart spike-a [OPTIONS]` | M0 100k-candle Direct3D 11 feasibility renderer (kept intact; `--benchmark`, `--simulate-device-loss-at`). |

The window runs at per-monitor DPI: layout uses logical DIPs scaled by the window DPI and chart canvas geometry is physical pixels. Resize, DPI changes, minimize/restore, focus loss and close are handled; a lost Direct3D device is recovered in place (device recreated and text cache cleared). `Esc` cancels a pending drawing/palette/dialog and never exits the app; close the window or use `Alt+F4` to exit (pending changes are flushed to a snapshot on exit). The graphics path is `ochart-ui` -> `ochart-render` display-list interpreter -> `D3d11Backend`; text is measured and painted with DirectWrite when available, falling back to the deterministic built-in bitmap rasterizer, and the same display list can be rasterized on the CPU for goldens and headless tests.

## 2. First launch: the demo workspace

On first launch OChart creates a clean workspace store in `%LOCALAPPDATA%\OChart\workspace` and opens the shell offline (Phase A performs **no network access**) with:

- **Active pane:** `DEMO:BTCUSD 1m` with 20,000 deterministic synthetic closed 1m bars ending at 2026-01-01T00:00:00Z (synthetic demo data, not market data; the demo feed publishes closed history only). Panes load on a named background worker (`ochart-data`); the pane body shows a loading state until history arrives, then candles with volume lane, major/minor grid, price/time axes, last-price line and tag, and crosshair. The default view shows the most recent bars at a 7 DIP bar width in the last ~200-bar window; wheel zoom and drag pan explore the full history.
- **Watchlist** on the left: `BTCUSD`, `ETHUSD`, `SOLUSD` with synthetic last price and signed percent change sampled from the same deterministic demo series a pane loads (so the quote matches the pane's last close). The list is virtualized (only visible rows plus four overscan rows are realized; 28 DIP rows).
- **Layout:** single pane. The top-bar **Layout** menu or `Ctrl+Shift+1..4` switches between single, 2 vertical, 2 horizontal and 4-pane grid; other panes default to ETHUSD, SOLUSD and XRPUSD 1m. Each pane has its own engine chart and an active-pane highlight.
- **Theme:** dark by default; light and high-contrast dark are available.
- **Status strip:** feed state chip (glyph + explicit uppercase label + colour), active venue/symbol/timeframe, display timezone selector, data delay/last-bar text, wall clock in the display timezone, autosave state, job count, and a `Recovered` button when the workspace was repaired on open.

A clean open shows no recovery notice. Everything in the demo path works offline.

## 3. Shell tour

### Top bar

- **OChart** brand.
- **Symbol search** field + **Symbol** dropdown: the dropdown lists demo symbols (`BTCUSD`, `ETHUSD`, `SOLUSD`, `XRPUSD`, `ADAUSD`, `DOGEUSD`, `BNBUSD`, `LTCUSD`) filtered by the search text (case-insensitive substring). Picking a symbol opens it in the active pane; `Enter` in the search field opens the first match and clears the filter.
- **Timeframe** dropdown: `1m`, `5m`, `15m`, `30m`, `1h`, `4h`, `1d`, `1w` for the active pane.
- **Indicator** menu: lists the nine built-in studies (SMA, EMA, VWAP, Bollinger Bands, RSI, MACD, ATR, Stochastic, Volume) with their placement. **(Phase B)** selecting one currently shows an informational toast that studies arrive in the next update; the studies and their runtime are merged in `ochart-indicators` (section 7).
- **Layout** menu: single, 2 vertical, 2 horizontal, 4 grid with checkmarks and shortcut hints.
- **Replay** and **Alerts** buttons: placeholders in Phase A. Replay shows an informational toast; Alerts opens a dialog explaining that bar-close alerts and signed webhooks arrive in Phase B.
- **Command palette** (magnifier) and **Settings** (gear) icon buttons; the palette is also `Ctrl+K`.

### Watchlist

- Header shows the symbol count. The row below holds a candidate **dropdown** (demo symbols not yet in the list) with **Add**, and a **Remove** icon button enabled when the active pane's symbol is in the list.
- Clicking a row (or focusing the list and using `Up`/`Down`/`Enter`) selects the symbol and opens it in the active pane; its dataset loads on the worker.
- Rows show symbol, synthetic last price (2 decimals) and signed percent change coloured by direction (+ green / - red / 0 neutral; text is always signed, never colour alone).
- Remove shows a toast with **Undo**; adding and removing are undoable with `Ctrl+Z`/`Ctrl+Y`.
- An empty watchlist shows an empty state ("No symbols yet"). Toggle the column with `Ctrl+B`.

### Chart panes

Each pane renders the engine's display list: candles, volume lane, major/minor grid, price and time axes (time axis on the bottom-most pane), last-price line and tag, active-pane outline, drawings and the crosshair with axis tags. The pane header shows the symbol (bold when active), venue + timeframe, and the OHLC + percent readout for the hovered crosshair bar (or last bar); when the crosshair leaves, the readout returns to the last bar. The header also shows the feed state chip when the feed state is not `LIVE`.

Pane states are explicit:

- **Loading:** "Loading history..." empty state explaining background generation.
- **Loaded:** chart.
- **Error:** "Couldn't load <symbol>" with the reason and a **Retry** button.
- **Empty:** "No bars for this range" with **Retry**.

Interactions: move the pointer for the crosshair; wheel to zoom time around the pointer; `Ctrl`+wheel to zoom the price axis of the pane under the cursor (switches it to a manual scale); left-drag on the plot with the Select tool to pan; click a pane header or body to make it the active pane. `Ctrl+=` / `Ctrl+-` zoom and `Ctrl+0` resets the active pane. Chart panes are not UI widgets in the accessibility semantics tree in Phase A; the semantic shell, pane headers, status strip and all dialogs are.

### Right tool rail

- Current tool code (`SEL`, `TL`, `RAY`, `HL`, `VL`, `BOX`, `FIB`, `TXT`, `MEA`) under the **TOOL** label.
- Nine tool buttons: **Select** plus **Trend line**, **Ray**, **Horizontal line**, **Vertical line**, **Rectangle**, **Fibonacci**, **Text** and **Measure**, with descriptive tooltips. Clicking a tool arms it on the active pane; two-click tools place a drawing with two plot clicks (`Shift` constrains line/ray angles to 45 degrees) and return to Select after placing a drawing. `Esc` cancels a pending preview and returns to Select. **Delete** removes the selected drawing.
- **MAG** toggle: magnet snap (also in Settings; snaps drawing anchors and crosshair price to OHLC values).
- **HIDE** / **LOCK** toggles: hide or lock all drawings in every pane.
- **Undo** / **Redo** icon buttons (disabled with empty history) and **Delete**.

Phase A drawings are **session-only** engine drawings on each pane's chart (not yet persisted or fully editable with handle drags, multi-select, copy/paste or text input). Selection handles, delete and hide/lock toggles already work. **(Phase B)** full drawing behaviour (persistence of drawings to the workspace as data-space anchors, move/resize, duplicate, copy/paste, text entry, z-order, per-drawing style/lock/hide, undo/redo integration) arrives with Phase B; the engine geometry and hit-testing for those tools are already merged in `ochart-engine`.

### Bottom status strip

- **Feed chip:** distinct glyph + uppercase label for exactly six states: `LIVE`, `RECONNECTING`, `STALE`, `DELAYED`, `OFFLINE`, `REPLAY`, each with its own colour and a description in the pane header chip. The demo feed reports `LIVE`.
- Active pane `VENUE SYMBOL TF`.
- **Timezone** dropdown listing every bundled IANA zone from `ochart_core::civil::TimeZone::available`; changing it immediately re-renders axes, status clock and readouts. Timezones are view-only: stored timestamps always remain UTC epoch milliseconds.
- Delay/last-bar text and a wall clock in the display timezone.
- Autosave state (`Autosave: Saved` / `Saving...` / `Failed`), pending job count (`N jobs`), and the `Recovered` button when a recovery notice is active.
- The strip is 32 DIP tall instead of the design token's 24 DIP so the 28 DIP dropdown control is not clipped (documented deviation).

## 4. Symbols, watchlists and timeframes

- **Symbols (Phase A):** the demo universe is the eight demo symbols listed above; picking one opens it in the active pane and loads its deterministic history on the background worker. Switching symbol, timeframe, layout or watchlist membership is undoable (`Ctrl+Z`/`Ctrl+Y`; 200 edits retained) and autosaved.
- **Timeframes (Phase A):** `1m`, `5m`, `15m`, `30m`, `1h`, `4h`, `1d`, `1w` from the top-bar dropdown. Stored timestamps are UTC epoch milliseconds; higher timeframes aggregate from 1m bars in deterministic UTC buckets (merged in `ochart-data`). In Phase A the demo feed serves closed history only; a provisional forming bar arrives with live venue feeds in Phase B.
- **Venues (Phase B):** wave-1 keyless venues (Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit) are listed in About with terms class and snapshot date, but are **not connected yet**; the six feed states are already wired in the shell for them. Each venue supports different native/derived timeframes, symbol formats and depth caps (for example Kraken caps history at 720 closed bars per request, Hyperliquid at 5,000); the full matrix is in [docs/adapters.md](adapters.md). Feed data is for private local use; provider terms apply ([docs/data-sources.md](data-sources.md)).

## 5. Navigating charts

- **Mouse:** pointer move shows the crosshair with snapped bar time/price and updates the pane readout; wheel zooms time around the pointer; `Ctrl`+wheel zooms the price axis (manual scale); left-drag on the plot with Select pans the visible bars; clicking a pane header or body activates that pane.
- **Keyboard (Phase A):** `Ctrl+=` zoom in, `Ctrl+-` zoom out, `Ctrl+0` reset the active pane's chart view (default bar width, auto price scale). `Esc` cancels a pending drawing and returns to Select.
- **Keyboard crosshair navigation (Phase B):** moving the crosshair by keyboard (`C`, arrows, O/H/L/C cycling, readout announcements) is a follow-up; see [docs/accessibility.md](accessibility.md) and [docs/shortcuts.md](shortcuts.md) ("Reserved for Phase B").
- The price scale is linear or logarithmic in the engine; Phase A exposes auto-fit and manual price zoom in the pane. Candles never rely on colour alone: up candles are hollow with an up wick, down candles are solid, doji draw a tick; a blue/orange colour-blind-safe up/down mode is **(Phase B)**.

## 6. Layouts and panes

- **Phase A layouts:** single pane, 2 panes vertical, 2 panes horizontal and a 2x2 4-pane grid, from the **Layout** menu or `Ctrl+Shift+1`..`Ctrl+Shift+4`. Two- and four-pane layouts use draggable splitters. Newly visible panes load their deterministic demo history on the background worker; switching layouts and panes is undoable.
- Each pane keeps its own symbol, timeframe, engine chart, drawings (session) and active-pane highlight; the active pane drives the top-bar symbol/timeframe controls, the tool rail and the status-strip labels.
- All four layouts, pane symbols/timeframes, active pane and watchlist visibility are restored from the workspace on restart.
- **(Phase B)** arbitrary saved layouts with custom names, rename/duplicate/delete/reset, more than four panes and per-pane study stacks follow the workspace schema (up to 64 layouts, 1..=32 panes each); Phase A exposes the four presets.
- The pane header menu, keyboard splitter resizing and `F6` region cycling from the design spec are **(Phase B)** targets; the Phase A Tab order is listed in [docs/shortcuts.md](shortcuts.md).

## 7. Studies (indicators) - Phase B UI, merged engine

The **Indicator** menu in the top bar lists the nine built-in studies with their placement; selecting one in this build shows an informational toast that studies arrive in the next update. The indicator runtime itself is already merged in `ochart-indicators` and covered by golden tests and the compute swarm; **adding studies to panes, editing inputs, own-pane plots, legend values and persisted study instances arrive with Phase B**.

| Study | Id | Pane | Plots | Inputs (default) |
|---|---|---|---|---|
| Simple Moving Average | `sma` | Overlay | `sma` | `period` 20 (1..=500) |
| Exponential Moving Average | `ema` | Overlay | `ema` | `period` 20 (1..=500) |
| Volume Weighted Average Price | `vwap` | Overlay | `vwap` | `anchor`: `utc_day` (default) or `continuous` |
| Bollinger Bands | `bollinger` | Overlay | `middle`, `upper`, `lower` | `period` 20 (2..=500), `multiplier` 2.0 (0.1..=10.0) |
| Relative Strength Index (Wilder) | `rsi` | Own pane | `rsi` | `period` 14 (1..=200) |
| MACD | `macd` | Own pane | `macd`, `signal`, `histogram` | `fast_period` 12, `slow_period` 26 (must be > fast), `signal_period` 9 |
| Average True Range (Wilder) | `atr` | Own pane | `atr` | `period` 14 (1..=200) |
| Stochastic Oscillator (slow) | `stochastic` | Own pane | `k`, `d` | `k_period` 14, `k_smooth` 3, `d_period` 3 |
| Volume | `volume` | Own pane | `volume` (histogram), `volume_ma` (line) | `ma_period` 20 (1..=500) |

- Values before warmup are blank (`NaN`) and become finite once enough bars exist; formulas, warmup lengths and degenerate-case behaviour are documented in [docs/studies.md](studies.md).
- Studies are computed without look-ahead (a value for bar `t` uses only bars up to `t`); forming-bar previews use a snapshot and never alter closed-bar results.
- Custom studies compiled against `ochart-sdk` (`IndicatorDefinition`) work the same way; see [docs/sdk/README.md](sdk/README.md) and `examples/example-indicator`. In v1 studies are compiled in; there is no plugin or script loader.
- Study instances and scalar settings are part of the workspace schema (merged in `ochart-storage`); the Settings dialog's compute-swarm concurrency/work-budget controls are persisted placeholders for Phase B.

## 8. Drawings

The right-hand tool rail offers Select plus eight drawing tools: **Trend line**, **Ray**, **Horizontal line**, **Vertical line**, **Rectangle**, **Fibonacci retracement** (levels 0, 0.236, 0.382, 0.5, 0.618, 0.786, 1 with price labels), **Text** and **Measure**.

- **Phase A (implemented, session-only):** choose a tool, click the anchor points (one for horizontal/vertical line and text, two for the others); two-click tools arm a preview and return to Select after placing a drawing. `Shift` while drawing constrains trend line/ray angles to 45 degrees. **MAG** (tool rail or Settings > Magnet snap) snaps anchors and crosshair price to OHLC values. `Esc` cancels a pending preview. Select a drawing to see its handles; **Delete** removes the selected drawing; **HIDE**/**LOCK** toggle visibility/locking for all drawings in every pane.
- Drawings created in Phase A live only for the session: they are not written to the workspace and are cleared on restart. **(Phase B)** data-space persistence of drawings in the workspace, handle drag move/resize, duplicate, copy/paste (`Ctrl+C`/`Ctrl+X`/`Ctrl+V`), text editing, per-drawing colour/width/fill/font style, z-order, per-drawing lock/hide and undo/redo coverage arrive with Phase B. The engine already stores data-space anchors (UTC time + price), never pixels, so drawings survive zoom, pan, scale changes and DPI changes; hit-testing, handle geometry, Measure stats and Fibonacci levels are merged in `ochart-engine` ([docs/engine.md](engine.md) section 8).

## 9. Alerts and webhooks - Phase B UI, merged engine

The **Alerts** button opens a placeholder dialog ("Alerts arrive in the next update - Bar-close price alerts, notifications and signed webhook delivery are planned for Phase B"). Rule editing, automatic bar-close evaluation, notifications/sound, webhook delivery and the delivery-history panel arrive with Phase B. The alert engine is already merged in `ochart-alerts` ([docs/alerts.md](alerts.md)); its behaviour, applying once wired:

- Alerts are evaluated **on bar close only**. **Condition:** price crosses **above**, **below** or **either side** of a level. **Mode:** `Once` or `Every crossing`; at most one trigger per rule, bar and condition. **Missed while closed:** `Ignore missed` (default) or `Evaluate missed`. Forming bars never trigger alerts; replay steps do not trigger alerts.
- **Webhooks (target behaviour, Phase B):** a rule can POST a signed JSON webhook when it triggers. Rules and persisted alert state keep only an opaque `webhook_secret_id`; secret values never enter the workspace document, rule records, events or logs. **Not implemented yet:** the app-side DPAPI-backed `SecretStore` (DPAPI-protected local storage or Windows Credential Manager), the alert/webhook settings UI and the delivery wiring. `ochart-alerts` already provides the `SecretStore` trait and an in-memory store for tests, the signing, SSRF-safe URL validation, retries and the redacted delivery log; `ochart-platform-windows` provides DPAPI `protect_secret`/`unprotect_secret` helpers. (The Settings dialog's "alert sound" toggle and "allow local/private webhook endpoints" opt-in are persisted placeholders for Phase B.)
- **Request and signature:** `POST` with `Content-Type: application/json`, `X-OChart-Timestamp` (attempt start, UTC milliseconds as decimal ASCII) and `X-OChart-Signature: sha256=<lowercase hex>` where `HMAC-SHA-256(key = secret, message = timestamp_bytes || body_bytes)` (timestamp header bytes followed directly by the raw body, no separator). The body is `WebhookPayload` schema version 1:

  ```json
  {
    "schema_version": 1,
    "event": "alert_triggered",
    "rule_id": "btc-above-100",
    "series": { "venue": "BINANCE", "symbol": "BTCUSDT", "timeframe": "1m" },
    "condition": "cross_above",
    "price": 101.0,
    "level": 100.0,
    "bar_time": 60000,
    "triggered_at_ms": 2000,
    "message": "BINANCE BTCUSDT (1m) alert: close 101 crossed above 100"
  }
  ```

  Payloads never contain the URL, secret, response data or account data.
- **SSRF protection (in tree, `ochart-alerts`):** only `http`/`https` URLs are accepted (max 2048 bytes, no userinfo, no whitespace/control characters). Before every attempt the host is resolved and every resolved address must be public unicast (loopback, private, link-local, multicast, broadcast, CGNAT, documentation, unique-local and reserved ranges are blocked, including IPv4-mapped IPv6 forms). Local endpoints are blocked unless the explicit local-endpoint opt-in is enabled.
- **Delivery (in tree, `ochart-alerts`):** 10 s timeout per attempt, at most 3 attempts, exponential backoff starting at 500 ms capped at 8 s, redirects are never followed, responses are read up to 64 KiB and never logged; only transport failures and 5xx are retried; one HTTP request per logged attempt; delivery log entries are redacted (secret replaced by `[redacted]`, control characters removed, 240-byte cap, no URL path/query, no response bodies) and dedupe/history survive restarts. DNS rebinding between validation and connect remains a documented residual risk ([docs/alerts.md](alerts.md)).

## 10. Replay - Phase B UI, merged engine

The **Replay** button shows an informational toast ("Replay mode arrives in the next update"). Replay playback, the replay bar, play/pause/step/speeds (1x, 2x, 5x, 10x, 50x), jump-to-date, buffering state and the `REPLAY` chrome arrive with Phase B. The leak-free replay core is already merged in `ochart-replay`: a `ReplayView` over closed bars exposes only bars up to the cursor (no bar, study value or alert can see to the right of the cursor), the cursor bar is treated as closed, forming/live updates stay outside the view, and a scheduler drives playback by elapsed time with cancellation/buffering ([docs/engine.md](engine.md) section 9). The top bar's Replay button is the Phase A placeholder for that wiring.

## 11. Importing data

**Phase A (implemented):** `Ctrl+O` (also in the command palette via **Import data...**) opens the **Import data** dialog:

- Enter or browse a CSV/JSON OHLCV file path, choose **Auto**/`CSV`/`JSON` format and a dataset name, then **Import**. The dialog opens with focus in the file path field, so the first `Esc` cancels that field and a second `Esc` closes the dialog.
- **Browse...** opens the native Windows file dialog in the windowed app (the headless test harness reports that the native dialog is unavailable).
- The import runs on the background worker (`ochart_data::import_reader`) and the accepted bars are saved with `save_imported_dataset` as `<name>.ochb` plus `<name>.meta.json` under `%LOCALAPPDATA%\OChart\datasets`.
- The result phase shows bars imported, rows read, duplicates removed, skipped rows and the first skipped-row details, or the error message. **Cancel** during a run cancels the cooperative token; **Import more** returns to the form. Completion and failure also raise a toast.
- **Import rules (merged in `ochart-data`, see [docs/data-format.md](data-format.md)):** CSV delimiter detection (comma, semicolon, tab), UTF-8 BOM stripping, RFC 4180 quoting, header detection and positional fallback `time, open, high, low, close, volume`; JSON top-level array or conventional rows key (for example `bars`, `data`, `candles`, `klines`); column aliases (for example `timestamp`/`ts`/`date` -> time, `o`/`openprice` -> open, `max` -> high, `min` -> low, `last`/`price` -> close, `vol`/`qty` -> volume) with separator/case normalisation; timestamp unit detection; every row validated (finite OHLCV, consistent ranges, non-negative volume); invalid rows skipped with line number and reason; limits: 1,000,000 rows by default, 512 MiB file, 1 MiB per line; dataset names restricted to safe 1-64 byte stems and reserved Windows device names (`CON`, `NUL`, `COM1`, ...) rejected.

**Phase B (pending):** opening an imported dataset in a chart pane, manual column mapping, preview of the first rows, timestamp-unit override, duplicate-policy selector and progress reporting. The Import dialog in Phase A takes a file path, format choice and dataset name only; datasets are saved but not yet selectable on a chart.

## 12. Exporting - Phase B

PNG/CSV/workspace export and workspace import (Replace/Merge) are **pending Phase B**; there are no export menu items in the Phase A shell. The underlying support is partly merged: `ochart-storage` provides workspace export/import with validation, migration and Replace/Merge modes ([docs/storage.md](storage.md)), and `ochart-render` / the platform WIC codec provide PNG encoding (the Phase A `--smoke --screenshot <png>` path already writes PNG frames). Exported workspace files contain no webhook secrets (only rule definitions and secret ids).

## 13. Settings

**Phase A (implemented):** `Ctrl+,` or the gear icon opens **Settings**. Changes apply immediately and are saved with the workspace; **Done** or `Esc` closes the dialog:

| Control | What it does |
|---|---|
| Theme | Dark / Light / High contrast; `Ctrl+Shift+T` toggles dark/light from anywhere (from high contrast it returns to dark) and the command palette offers **Theme: Dark / Light / High contrast**. |
| Display timezone | Same list as the status-strip timezone dropdown; applies to axes, status clock and readouts immediately (view-only). |
| Magnet snap | Snaps drawing anchors and crosshair price to OHLC values (same as the rail `MAG` toggle). |
| Reduce motion | Stops the toolkit's rotating busy spinner and disables motion (see [docs/accessibility.md](accessibility.md)). |
| Alert sound | Persisted placeholder for Phase B alert delivery. |
| Allow local/private webhook endpoints | Persisted placeholder for the Phase B webhook opt-in (default off). |
| Compute swarm concurrency (1-16 workers) and work budget (100-1,000,000 units) | Persisted placeholders for Phase B. |

**(Phase B)** the fuller Settings dialog from the design spec (General, Appearance, Chart, Data & Feeds with the provider table and **Reset feed connections**, Shortcuts) and the in-app shortcuts screen follow in later phases. The Phase A shortcuts are documented in [docs/shortcuts.md](shortcuts.md).

## 14. Keyboard shortcuts

The complete, verified Phase A map is in **[docs/shortcuts.md](shortcuts.md)** (global commands, layouts, command palette, text fields, numeric inputs, charts, watchlist, menus/dialogs, Tab order and focus, and the keys reserved for Phase B). Most used:

| Shortcut | Action |
|---|---|
| `Ctrl+K` | Command palette (type to fuzzy-filter commands; `Up/Down`, `PageUp/PageDown`, `Home/End`, `Enter` to run, `Esc` to close) |
| `Ctrl+O` | Import data... |
| `Ctrl+,` | Open Settings |
| `F1` | About OChart (version, licences, adapter notices, **Copy diagnostics**) |
| `Ctrl+S` | Save workspace snapshot immediately |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo view edits (symbol, timeframe, layout, watchlist add/remove, pane switching) |
| `Ctrl+Shift+T` | Toggle dark / light theme |
| `Ctrl+B` | Toggle watchlist |
| `Ctrl+Shift+1`..`4` | Layout: single pane, 2 vertical, 2 horizontal, 4-pane grid |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Zoom in / zoom out / reset active chart view |
| `Esc` | Cancel: closes palette/dropdown/menu/modal, reverts an edited field first, or cancels a pending drawing and returns to Select; never exits the app |
| `Alt+F4` / window close | Exit (pending changes are flushed to a snapshot) |

Single-key character shortcuts are suppressed while a text or numeric field is focused; only `Ctrl`/`Alt` chords and function keys fire. Clicking a chart pane does not move keyboard focus into it (chart regions are not UI widgets in Phase A). Reserved for Phase B: `Ctrl+Shift+A` new alert, `Ctrl+Shift+R` replay, replay transport keys, drawing copy/paste/duplicate, study shortcuts and export shortcuts.

## 15. Where your data lives

| Path (under `%LOCALAPPDATA%\OChart`) | Contents |
|---|---|
| `workspace\workspace.json` | Current checksummed workspace snapshot (preferences, watchlists, layouts, studies, drawings, alert rules, dataset metadata) |
| `workspace\workspace.json.bak` | Previous good snapshot, rotated on every snapshot |
| `workspace\journal.jsonl` | Append-only journal of saved documents since the snapshot; replayed on start |
| `workspace\app-prefs.conf` | Phase A UI preferences sidecar: high-contrast theme selection, reduced motion, alert sound, local webhook opt-in, swarm concurrency/budget, watchlist visibility |
| `workspace\workspace.corrupt.<n>.json` | Quarantined corrupt files, preserved and never deleted |
| `workspace\*.tmp` | Temporary files left by a crash; removed with a warning on next start |
| `datasets\<name>.ochb` + `<name>.meta.json` | Imported datasets (checksummed columnar bars + metadata) |
| Logs / crash data | Local only, never uploaded automatically (policy; crash-log writer pending Phase B) |

- **Saved in Phase A:** theme, display timezone, magnet snap, watchlist symbols, active layout mode, active pane, every pane's symbol and timeframe, and the `app-prefs.conf` sidecar values listed above.
- **When:** view edits are debounced 250 ms into the journal; a full snapshot is written every 30 seconds while editing, on `Ctrl+S`, and on exit. The undo stack retains 200 edits; a new edit clears the redo stack.
- **Restore:** startup restores the workspace before loading pane data; restoring a 4-pane layout reloads all visible panes on the worker.
- **Recovery:** if the snapshot is corrupt the store restores the backup, discards incomplete journal tails, preserves corrupt files as `workspace.corrupt.<n>.json` and never deletes user data. OChart shows a visible inline recovery banner ("Workspace recovered: ...") with **Details** (a dialog listing the store's warnings and preserved files) and **Dismiss**, plus a `Recovered` button in the status strip. Files written by a newer OChart version are never modified - the newer app must open them.
- **Backups:** copy the `%LOCALAPPDATA%\OChart\workspace` folder while OChart is closed, or use workspace export **(Phase B)**. Only one running OChart process should own a workspace folder.
- **Uninstall** keeps `%LOCALAPPDATA%\OChart` unless you confirm removal in the interactive uninstaller prompt; silent uninstall always keeps it.

## 16. Data sources, privacy and your responsibilities

- **Phase A is offline:** the demo workspace uses deterministic synthetic data generated locally; no network connection is made. Wave-1 keyless venue adapters (Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit) are merged in `ochart-adapters` and listed in About, but are not connected in the Phase A shell; live feeds, the six feed states driven by real data and historical backfill arrive with Phase B.
- **Keyless public feeds (Phase B):** no API key, account or OChart server; connections go directly from your PC to public endpoints. Keyless does not mean licence-free: data is for your private local use only, provider terms and attribution apply, and OChart does not redistribute market data. Re-check [docs/data-sources.md](data-sources.md) for endpoints, limits and terms snapshots.
- **Offline and explicit states:** the demo source and CSV/JSON import work with no network. When live feeds arrive, a failing or rate-limited venue only affects its own series and the pane shows reconnecting, stale, delayed or offline explicitly - stale data is never presented as live.
- **Privacy:** no telemetry, analytics, trackers, ads or automatic uploads. Outbound traffic will be limited to enabled data adapters and webhooks you configure. Crash logs and optional minidumps, when implemented in Phase B, stay on your PC under `%LOCALAPPDATA%\OChart` and are never uploaded automatically. See [SECURITY.md](../SECURITY.md) and [docs/security/threat-model.md](security/threat-model.md).
- **About > Copy diagnostics** copies version, renderer, theme, timezone, DPI, viewport, layout, active pane and schema version only - no secrets, paths or market data.

## 17. Troubleshooting

| Symptom | What to do |
|---|---|
| Clicking **Indicator**, **Replay** or **Alerts** says the feature arrives in the next update / opens a placeholder dialog | Expected in Phase A: studies UI, replay UI and alert delivery UI are Phase B (#23). The engine/runtime crates are merged and tested at crate level. |
| An imported dataset does not show up on a chart | Phase A saves the dataset under `%LOCALAPPDATA%\OChart\datasets` (result phase shows counts); opening datasets on charts, column mapping and preview are Phase B. |
| A pane shows "Couldn't load <symbol>" or "No bars for this range" | The background demo load failed or returned no bars; press **Retry**. The pane error state is covered by goldens; real feed error handling arrives with Phase B. |
| "Workspace recovered" banner on start | The previous snapshot or journal tail was corrupt; OChart restored the backup, removed stale temp files and copied the bad file to `workspace.corrupt.<n>.json`. Press **Details** to see the warnings/preserved files or **Dismiss**; re-check recent changes and keep the quarantine file if you report the issue. |
| "This workspace was created by a newer version" | Update OChart; older builds refuse to modify newer files. |
| Import skips rows or fails | The result phase lists every skipped row with line number and reason and shows the error for structural failures; check the format choice, timestamp unit detection and column aliases (section 11). Manual column mapping and preview are Phase B. |
| `Esc` does not close the window | By design: `Esc` cancels the palette/dialog/pending drawing first. Close the window or press `Alt+F4`; if focus is in a dialog text field, the first `Esc` reverts the field and a second closes the dialog. |
| Settings show "placeholder for Phase B" labels | Alert sound, local/private webhook opt-in and compute-swarm concurrency/budget are persisted placeholders until the Phase B delivery/studies wiring lands. |
| Webhook/alerts issues (Phase B) | When alert delivery UI lands: alerts evaluate on bar close only, forming bars and replay steps never trigger, `Once` rules disable after the first trigger, webhooks require http/https without userinfo and refuse redirects; local/private endpoints need the explicit opt-in. See [docs/alerts.md](alerts.md). |

## 18. Pending Phase B (issue #23) and follow-ups

- **Studies UI:** add/remove studies on panes, overlay/own-pane plots, inline inputs and legend values, persisted study instances, compute-swarm settings wiring.
- **Drawings:** workspace persistence of drawings (data-space anchors), move/resize handles, duplicate/copy/paste, text editing, per-drawing style/lock/hide, z-order, undo/redo integration.
- **Alerts and webhooks:** rule editor/panel, automatic bar-close evaluation in the app, native notifications/sound, webhook delivery with the DPAPI-backed `SecretStore` (app-side store, settings UI and wiring), redacted delivery history.
- **Replay UI:** replay bar, play/pause/step, speeds 1x/2x/5x/10x/50x, jump to date, buffering state, `REPLAY` chrome.
- **Live feeds:** connect the wave-1 keyless adapters, live/forming updates, backfill and real feed error handling.
- **Import/export:** open imported datasets on charts, column mapping, preview, timestamp-unit override, duplicate policy selector, progress; PNG/CSV/workspace export and workspace import (Replace/Merge).
- **Accessibility:** Windows UI Automation provider bridge, keyboard chart crosshair navigation, in-app shortcuts screen; see [docs/accessibility.md](accessibility.md) for the verification checklist and [docs/design/accessibility.md](design/accessibility.md) for the full target map.
- **Diagnostics/security wiring:** app-level crash-log writer (local-only), app-level redaction, README screenshots.
- **Verification:** clean Windows 10/11 VM installer/uninstall checks, UIA/Narrator checks, release benchmark re-run - tracked in [docs/testing.md](testing.md).

Phase A behaviour above matches the merged app shell; the headless/golden test names and command-line diagnostics are summarised in [docs/testing.md](testing.md) and [docs/shortcuts.md](shortcuts.md).
