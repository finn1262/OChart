# OChart user guide

> **Status (2026-12-26, `0.1.0-beta.1` development branch):** this guide describes the behaviour of the `v0.1.0-beta.1` beta as fixed by the approved plan, the design specs under [docs/design/](design/README.md), the merged UI toolkit (`ochart-ui`, [docs/ui-toolkit.md](ui-toolkit.md)) and the merged product crates (`ochart-data`, `ochart-adapters`, `ochart-indicators`, `ochart-engine`, `ochart-replay`, `ochart-storage`, `ochart-alerts`). The native app shell (issue #23) is being integrated in a separate PR and is **not visible in this branch's executable yet** (`ochart` currently offers the `fetch` command, the `spike-a` renderer demo and, once the app PR merges, `--smoke`). UI paths, labels and defaults marked *(to be confirmed after app merge)* follow the wireframes and will be checked against the running application before the beta release. Engine, storage, alert, replay and data behaviour described here is already merged and tested at crate level.

OChart is a local-first native charting workstation for Windows 10 and Windows 11 (x64). It needs no account, no server, no browser engine and no API key. It is not affiliated with TradingView. Nothing in OChart is investment advice.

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

### Requirements and files

- Windows 10 (22H2) or Windows 11, x64. Per-monitor DPI v2, Windows 10/11 compatibility and UTF-8 code page are declared in the embedded manifest. No separate runtime is needed (no .NET, WebView2 or Visual C++ redistributable).
- Verify downloads against `SHA256SUMS.txt` (SHA-256 of the zip and the installer):
  ```powershell
  Get-FileHash .\ochart-0.1.0-beta.1-windows-x64-portable.zip -Algorithm SHA256
  Get-Content .\SHA256SUMS.txt
  ```
- Your data is stored per user in `%LOCALAPPDATA%\OChart` (see section 15), separate from the program folder.

## 2. First run and the demo chart

On first start OChart opens with a synthetic **demo chart** so there is something meaningful on screen without any feed or file: deterministic synthetic bars generated locally (clearly labelled as demo/synthetic, never presented as market data). The default layout is a single chart pane with a watchlist on the left, the drawing tool rail on the right and the status strip at the bottom *(to be confirmed after app merge)*. No network connection is required until you choose a live venue or alert webhook.

## 3. Window layout

```text
+----------------------------------------------------------------------------------+
| (O) [ BTC/USDT  search v ] | [1m v] [+ Indicator] [Layout] [Replay] [Alerts] [gear] |  <- top bar (title bar)
+----------------+-----------------------------------------------+-----------------+
| Watchlist  [+] | Pane header: symbol, venue, timeframe, legend, OHLC, feed chip |  drawing
| Symbol  Last   | chart plot (candles, overlays, volume lane)    |  tool rail
| ...            |                                               |  (right)
| [ + Add ]      | === splitter ===  own-pane study (e.g. RSI)   |                 |
|                | time axis (bottom pane only)                  |                 |
+----------------+-----------------------------------------------+-----------------+
| [dot] LIVE  Binance BTC/USDT 1m | UTC | 14:32:05 | Replay: off | jobs            |  <- status strip
+----------------------------------------------------------------------------------+
```

- **Top bar** (doubles as the window title bar): app menu, symbol search, timeframe selector, Add indicator, Layout menu, Replay, Alerts, Settings and window caption buttons.
- **Watchlist** (left): switchable, sortable lists of symbols; collapsible with `Ctrl+B`.
- **Chart column**: one or more stacked panes, each with a pane header (symbol, venue, timeframe, study legend, OHLC readout, feed-state chip, pane menu) and a splitter.
- **Tool rail** (right): drawing tools plus hide-all and lock toggles.
- **Status strip**: feed state (live, reconnecting, stale, delayed, offline, replay), timezone, data delay, clock, replay segment, background jobs and alerts badge. The feed state is always shown with a glyph, uppercase label and color; stale or offline data is never styled as live.

## 4. Symbols, watchlists and timeframes

- **Symbol search:** `Ctrl+Shift+S` (or the symbol box in the top bar) opens search; type to filter, `Up/Down` to highlight, `Enter` opens the symbol in the active pane, `Ctrl+Enter` opens it in a new pane below, `Esc` restores the previous symbol.
- **Watchlists:** choose a watchlist from the selector, add symbols with the add button or `Insert`, open the selected row with `Enter` (`Ctrl+Enter` for a new pane), remove with `Delete` (undoable via the toast), sort by Symbol, Last or Chg%, and open the row context menu with `Shift+F10`. Watchlists, their entries and the selected layout are saved in your workspace.
- **Timeframes:** `1m`, `5m`, `15m`, `30m`, `1h`, `4h`, `1d`, `1w`. Use the top-bar selector or, with the chart focused, keys `1`-`8`. Higher timeframes aggregate from 1m bars in deterministic UTC buckets; only complete buckets become closed history. The last bar of a live series is provisional (**forming**): it is shown distinctly, never written into closed history and never triggers a bar-close alert until it closes.
- **Venues and symbols:** wave-1 keyless venues are Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid and Deribit, plus the synthetic demo/placeholder source. Each venue supports different native and derived timeframes, symbol formats and history depth limits (for example Kraken caps history at 720 closed bars per request and Hyperliquid at 5,000). The full matrix is in [docs/adapters.md](adapters.md). Feed data is for private local use; provider terms apply (see [docs/data-sources.md](data-sources.md)).

## 5. Navigating charts

- Mouse: wheel zooms anchored at the cursor, left-drag pans, dragging a pane splitter resizes panes, double-clicking the price axis resets auto-fit.
- Keyboard with the chart focused: `Left/Right` pan 10% (`Shift`: 50%), `Up/Down` or `+`/`-` zoom in/out (1.25×), `Home/End` jump to the oldest loaded / latest bar, `R` reset the price scale to auto-fit, `C` toggles the keyboard crosshair (arrows move between bars and through O/H/L/C values with a readout).
- The price scale is linear or logarithmic per pane; the time axis shows the view-only display timezone (default UTC), switchable from the status strip.
- Candles never rely on color alone: up candles are hollow with an up wick, down candles are solid, doji draw a tick; the Appearance settings offer a color-blind-safe blue/orange up/down palette.

## 6. Layouts and panes

- Layouts hold 1, 2 or 4 chart panes (the workspace schema accepts 1..=32 panes per layout, up to 64 layouts). The **Layout** menu offers saved layouts, single-pane default and split presets, plus New layout, Rename, Duplicate, Delete and Reset layout *(to be confirmed after app merge)*.
- Add an own-pane study (RSI, MACD, ATR, Stochastic, Volume) and OChart splits the active pane or appends an own pane for it; panes share the time scale, and the crosshair/time range can be synchronized across panes.
- Removing a pane that contains studies asks for confirmation (default on in Settings).
- `F6`/`Shift+F6` cycles regions: top bar -> watchlist -> chart panes -> tool rail -> status strip. Focused splitters resize with `Up/Down` (8 DIP, `Shift`: 32 DIP), `Home/End` or `Enter` to restore the default split.

## 7. Studies (indicators)

Choose **+ Indicator** in the top bar (search, then pick a study; overlays are added to the price pane, others to their own pane) and edit its inputs in the inline settings or the study legend. Nine built-in studies ship with the beta:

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

- Values before warmup are blank (`NaN`) and plots show a finite value once enough bars exist. Formula details, warmup lengths and degenerate-case behaviour are documented in [docs/studies.md](studies.md).
- Studies are computed without look-ahead: a value for bar `t` uses only bars up to `t`; forming bars are previewed from a snapshot and never alter closed-bar results.
- Custom studies compiled against `ochart-sdk` (`IndicatorDefinition`) work the same way; see [docs/sdk/README.md](sdk/README.md) and `examples/example-indicator`. In v1 studies are compiled in; there is no plugin or script loader.
- Study instances and their settings are saved per layout/pane in the workspace.

## 8. Drawings

The right-hand tool rail offers Select plus eight drawing tools: **Trendline**, **Ray**, **Horizontal line**, **Vertical line**, **Rectangle**, **Fibonacci retracement** (levels 0, 0.236, 0.382, 0.5, 0.618, 0.786, 1 with price labels), **Text** and **Measure**.

- Choose a tool, click the anchor points (one for horizontal/vertical line and text, two for the others), and press `Esc` to cancel placement. With the keyboard crosshair active, `Enter` places anchors.
- Shift while drawing or resizing a trendline/ray snaps the angle to 45° steps. Magnet mode snaps anchors to the nearest bar time and OHLC price; otherwise anchors are placed at the free price/time position.
- Select a drawing to move it (drag), resize it with its 8×8 handles, delete it with `Delete`/`Backspace`, duplicate/copy with `Ctrl+C`/`Ctrl+V` (the copy is shifted one bar later and clamped to the replay cursor in replay), or use the row/pane context menu for properties, style (color, width 0.5..=8.0, fill opacity, font size), lock, hide, bring to front/send to back.
- Undo/redo with `Ctrl+Z`/`Ctrl+Y` covers drawing creation, edits and deletions.
- Drawings store **data-space anchors** (UTC time + price), never pixel coordinates, so they survive pan, zoom, scale changes, resizing and DPI changes. The Measure tool shows price delta, percent change, bar count and duration.
- Text drawings are edited through their in-chart text editor (`Ctrl+Enter` commits, `Esc` cancels, `Enter` inserts a newline) *(to be confirmed after app merge)*.

## 9. Alerts and webhooks

Open **Alerts** in the top bar (or `Ctrl+Shift+A` for a new alert on the active pane's symbol) *(dialog/menu wiring to be confirmed after app merge; the alert engine, rule state, SSRF validation, signing and delivery log are in `ochart-alerts`)*. Alerts are evaluated **on bar close only**:

- **Condition:** price crosses **above**, **below**, or **either side** of a level (any crossing of the level compared with the previous closed bar).
- **Mode:** `Once` (disable after the first trigger) or `Every crossing`. At most one trigger fires per rule, bar and condition.
- **Sound and notification:** alerts can play the system sound and raise a native Windows notification. Triggered and missed alerts are also listed in the alert history; alerts keep running while the window is minimized.
- **Missed while closed:** choose `Ignore missed` (default) or `Evaluate missed`. With evaluation enabled, a hit detected at next launch is announced as "triggered while OChart was closed" and recorded with the closing bar that crossed.
- **Replay:** while replay is active new alerts cannot be created; existing rules do not fire from replay steps. Forming bars never trigger alerts.

### Webhooks

A rule can POST a signed JSON webhook when it triggers. The rule keeps only an opaque secret id; secret values never enter the workspace document, rule records, events or logs. The `ochart-alerts` crate already provides the signing, SSRF-safe URL validation, retries and redacted delivery log, and `ochart-platform-windows` provides DPAPI `protect_secret`/`unprotect_secret` helpers. **Pending issue #23 (not current behaviour):** the app-side DPAPI-backed `SecretStore` (DPAPI-protected local storage or Windows Credential Manager), the settings UI for entering the webhook URL/secret and the local-endpoint opt-in are wired with the native app shell; `ochart-alerts` currently ships only the `SecretStore` trait and an in-memory store for tests, and no app code stores webhook secrets yet. This section will be confirmed after the app merge.

- **Request:** `POST` with `Content-Type: application/json`, `X-OChart-Timestamp` (attempt start, UTC milliseconds as decimal ASCII) and `X-OChart-Signature: sha256=<lowercase hex>`.
- **Signature:** `HMAC-SHA-256(key = secret, message = timestamp_bytes || body_bytes)` - the timestamp header ASCII bytes followed directly by the raw body bytes, no separator. The body is `WebhookPayload` schema version 1:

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
- **SSRF protection:** only `http`/`https` URLs are accepted (max 2048 bytes, no userinfo, no whitespace/control characters). Before every attempt the host is resolved and every resolved address must be public unicast (loopback, private, link-local, multicast, broadcast, CGNAT, documentation, unique-local and reserved ranges are blocked, including IPv4-mapped IPv6 forms). **Allow local webhook endpoints** in the alert settings is an explicit opt-in for `127.0.0.1`/LAN receivers and defaults to off.
- **Delivery:** 10 s timeout per attempt, at most 3 attempts, exponential backoff starting at 500 ms capped at 8 s, **redirects are never followed**, responses are read up to 64 KiB and never logged. Only transport failures and 5xx responses are retried (4xx and blocked redirects are final). One HTTP request is sent per logged attempt.
- **Delivery log:** every attempt is recorded in the alert history with outcome as text (`DELIVERED 200`, `RETRY 1/3 503`, `FAILED`), time, host, duration and redacted detail (secrets replaced by `[redacted]`, control characters removed, 240-byte cap, no URL path/query, no response bodies). History and dedupe state survive restarts (up to 512 log entries and 4096 dedupe keys).
- **Residual risk:** DNS rebinding between validation and connect cannot be fully closed without connection pinning; see [docs/alerts.md](alerts.md).

## 10. Replay

Bar replay lets you step through history without seeing the future. Choose **Replay** in the top bar (or `Ctrl+Shift+R`), pick the start point (first visible bar or a specific UTC date/time), then use the replay bar:

- `Space` or the play button plays/pauses; speeds are 1×, 2×, 5×, 10× and 50×; `Left/Right` step one bar (`Shift`: 10 bars), `Home/End` jump to the replay start/end, `Esc` exits replay. Playback auto-pauses at the end of loaded history and shows a buffering state while more history is loading.
- The replay cursor bar is treated as closed, and **no bar, tick, study value, alert or drawing segment to the right of the cursor is exposed** - not for drawing, hit-testing or alerts. Forming/live updates are buffered outside the replay view.
- Studies and alerts recompute from the revealed bars only. While replay is active, the symbol box, timeframe selector, Add indicator and Layout controls are disabled with an explanatory tooltip (exit replay to change them); the pane header, replay bar and status strip show a `REPLAY` indicator.
- `Ctrl+Shift+R` toggles replay *(to be confirmed after app merge; replay wiring is issue #23/#25 integration)*.

## 11. Importing data

`Ctrl+Shift+I` (or app menu > **Import data...**) opens the Import dialog. It accepts CSV and JSON OHLCV files chosen with the file dialog or dropped onto the window.

- **CSV:** delimiter detected from the first record (comma, semicolon or tab); UTF-8 BOM stripped; RFC 4180 quoting (`"..."` with `""` escapes); blank lines skipped; the first record is treated as a header when it contains no numeric field and is not an ISO-8601 timestamp, otherwise the fixed positional order `time, open, high, low, close, volume`. Extra columns are ignored; rows missing a required column are skipped and reported.
- **JSON:** a top-level array of rows, or an object with a conventional rows array (`bars`, `data`, `candles`, `klines`, `result`, `values`, `ohlcv`, `rows`, `records`, `items`, case/separator-insensitive). Rows are objects keyed by column name or positional arrays, all the same shape; other object fields are ignored.
- **Column aliases:** without a manual mapping, headers are matched after normalising case and separators: time (`time`, `timestamp`, `ts`, `date`, `datetime`, `opentime`, `opentimestamp`, `starttime`, `starttimestamp`, `t`, `epoch`, `unix`), open (`open`, `o`, `openprice`), high (`high`, `h`, `highprice`, `max`), low (`low`, `l`, `lowprice`, `min`), close (`close`, `c`, `closeprice`, `last`, `lastprice`, `price`), volume (`volume`, `vol`, `v`, `basevolume`, `baseassetvolume`, `volumebase`, `qty`, `quantity`). You can override the mapping and timestamp unit (auto, seconds, milliseconds, microseconds) in the dialog preview.
- **Validation:** every row is checked; invalid rows are skipped and listed with line number and reason (non-finite numbers, high/low inconsistencies, negative volume, duplicate timestamps per your duplicate policy Keep latest / Keep first / Reject). Timestamps are converted to UTC epoch milliseconds. Limits: 1,000,000 rows by default, 512 MiB file, 1 MiB per line; the import is cancellable and returns no partial result when cancelled.
- **Result:** a report shows rows read, accepted, skipped and duplicates removed. Accepted bars become a local dataset saved in the workspace as `<name>.ochb` (checksummed columnar bars) plus `<name>.meta.json`; dataset names are limited to safe 1-64 byte file stems, must not start or end with a separator and must not be reserved Windows device names (`CON`, `NUL`, `COM1`, ...). The dataset can be opened in any pane like a venue symbol.
- The dialog UI (configure -> progress -> result phases, preview of the first valid rows, column mapping selects) follows [docs/design/wireframes.md section 10](design/wireframes.md); exact widget layout is *to be confirmed after app merge*.

## 12. Exporting

- **Workspace export:** app menu > **Export workspace...** writes a plain, pretty-printed schema-v1 workspace document (watchlists, layouts, studies, drawings, alert rules, dataset metadata, preferences) to a JSON file. **Import workspace** reads one back (max 32 MiB; compact document must fit 16 MiB) in either **Replace** mode (the imported document replaces your workspace) or **Merge** mode (existing content stays; exact duplicates are skipped, imported items with conflicting ids get deterministic `-imported` ids, dataset references are remapped, imported preferences are ignored unless the current workspace has none). Imported documents are migrated and validated before use.
- **Chart PNG:** export the active chart as a PNG image via the platform image codec (WIC; images are capped at 16,384 px per side and 33.5 megapixels).
- **Bars CSV:** export a series as chart-ready CSV (`time,open,high,low,close,volume`).
- Exported workspace files contain no webhook secrets (only rule definitions and secret ids). The exact menu labels and dialog flows for PNG/CSV export are *to be confirmed after app merge*.

## 13. Settings

`Ctrl+,` opens Settings (also `F1` for the Shortcuts tab). Changes apply immediately; there is no OK/Apply step. Tabs *(to be confirmed after app merge)*:

| Tab | What you can change |
|---|---|
| General | Confirm before removing a pane that contains studies; desktop notification when an alert fires while the window is unfocused; restore last workspace and layout on start (always on in v1); startup notice about recovered workspaces (read-only status). |
| Appearance | Theme: **Dark** (default), **Light**, **High contrast dark**, **High contrast light**; "Use Windows high contrast theme when active" (default on; switches live); Reduced motion: Follow Windows (default), Always reduce, Never reduce; Up/down colors: Green/Red (default) or Blue/Orange (color-blind safe). |
| Chart | Show volume lane in main pane; show minor grid lines (disabled in high contrast); default display timezone (the status-strip timezone is the live control). |
| Data & Feeds | Read-only provider table (venue, status, terms class, terms snapshot date, wave), the local-use notice ("OChart connects directly to public venue feeds from this PC. Data is for personal local use only; provider terms apply. OChart does not redistribute market data.") and **Reset feed connections** (reconnects and refetches after a confirmation). |
| Shortcuts | Read-only, searchable shortcut reference grouped by context. |

Reduced motion zeroes every UI animation (no fades, slides, rotating spinners or tick flashes) while keeping focus rings, selection bars, progress and live announcements; charts never animate data, pans, zooms or replay steps regardless. High-contrast themes remove gradients, shadows, tinted chips and minor grid and thicken chart strokes. See [docs/accessibility.md](accessibility.md) for the full keyboard map and theme details.

## 14. Keyboard shortcuts (most used)

| Shortcut | Action |
|---|---|
| `Ctrl+K` | Command palette (type `>` commands, `@` symbols, `#` settings) |
| `Ctrl+Shift+S` | Symbol search |
| `Ctrl+Shift+I` | Import data |
| `Ctrl+Shift+A` | New alert for the active pane symbol |
| `Ctrl+Shift+R` | Start / exit replay |
| `Ctrl+B` | Toggle watchlist |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo (drawings or workspace edits by focus) |
| `Ctrl+,` / `F1` | Settings / Shortcuts reference |
| `F6` / `Shift+F6` | Next / previous region |
| `F10` | Focus top bar |
| `Esc` | Dismiss topmost tooltip, menu, placement, selection or dialog |
| Chart: `1`-`8` | Timeframe 1m, 5m, 15m, 30m, 1h, 4h, 1d, 1w |
| Chart: `Left/Right`, `Up/Down`/`+`/`-`, `Home/End`, `R`, `C` | Pan, zoom, jump to ends, auto-fit price scale, keyboard crosshair |
| Replay: `Space`, `Left/Right`, `Home/End` | Play/pause, step bar(s), jump to start/end |

The complete map (dialogs, menus, palette, watchlist, drawing tools, text editor, splitters) is in [docs/accessibility.md](accessibility.md#2-keyboard-map).

## 15. Where your data lives

| Path (under `%LOCALAPPDATA%\OChart`) | Contents |
|---|---|
| `workspace\workspace.json` | Current checksummed workspace snapshot (preferences, watchlists, layouts, studies, drawings, alert rules, dataset metadata) |
| `workspace\workspace.json.bak` | Previous good snapshot, rotated on every snapshot |
| `workspace\journal.jsonl` | Append-only journal of saved documents since the snapshot; replayed on start |
| `workspace\workspace.corrupt.<n>.json` | Quarantined corrupt files, preserved and never deleted automatically |
| `workspace\*.tmp` | Temporary files left by a crash; removed with a warning on next start |
| Datasets | Imported `.ochb` files with `.meta.json` sidecars |
| Alerts state | Rule runtime state, dedupe keys, delivery history |
| Logs / crash data | Local only; never uploaded automatically |

- **Crash and corruption recovery:** OChart verifies checksums on load, falls back to `workspace.json.bak` if the snapshot is corrupt, discards a torn journal tail with a warning and repairs the journal, and starts fresh only if no valid snapshot, backup or journal record exists. Corrupt files are renamed to `workspace.corrupt.<n>.json` rather than deleted so you can inspect or send them. A visible warning reports what was recovered; files written by a newer OChart version are never modified - the newer app must open them.
- **Backups:** copy the `%LOCALAPPDATA%\OChart\workspace` folder while OChart is closed, or use **Export workspace...**. Only one running OChart process should own a workspace folder.
- **Uninstall** keeps `%LOCALAPPDATA%\OChart` unless you confirm removal in the uninstaller prompt; silent uninstall always keeps it.

## 16. Data sources, privacy and your responsibilities

- **Keyless public feeds:** Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid and Deribit are connected directly from your PC to their public endpoints; no API key, account or OChart server is involved. Keyless does not mean licence-free: data is for your private local use only, provider terms and attribution apply, and OChart does not redistribute market data. Re-check [docs/data-sources.md](data-sources.md) for endpoints, limits and terms snapshots.
- **Offline:** the synthetic demo source and CSV/JSON import work with no network. A failing or rate-limited venue only affects its own series: the pane shows reconnecting, stale, delayed or offline state explicitly and never presents stale data as live.
- **Privacy:** no telemetry, analytics, trackers, ads or automatic uploads. The only outbound traffic is enabled data adapters and webhooks you configure. Crash logs stay on your PC.
- **Security:** see [SECURITY.md](../SECURITY.md) and [docs/security/threat-model.md](security/threat-model.md).

## 17. Troubleshooting

| Symptom | What to do |
|---|---|
| A pane shows STALE, DELAYED, OFFLINE or RECONNECTING | The app retries with backoff and shows the state explicitly; check your connection or use **Settings > Data & Feeds > Reset feed connections**. Cached or demo data stays labelled as such. |
| A venue rejects a timeframe or history depth | Each venue has native and derived timeframes and depth caps (see [docs/adapters.md](adapters.md)); pick a supported timeframe or shorter history. |
| Import skips rows | Open the result summary: every skipped row is listed with line number and reason. Check the timestamp unit and column mapping. |
| "Recovered from backup" or quarantine warning on start | The previous snapshot or journal tail was corrupt; OChart recovered automatically and copied the bad file to `workspace.corrupt.<n>.json`. Your latest changes may be missing; re-check the workspace and keep the quarantine file if you report the issue. |
| "This workspace was created by a newer version" | Update OChart; older builds refuse to modify newer files. |
| Webhook blocked / failed | Check that the URL is `http` or `https` with no userinfo, that redirects are not involved, and that local/private addresses are only used with **Allow local webhook endpoints** enabled. The delivery log shows each attempt's outcome and redacted detail. |
| Alerts did not fire | Alerts evaluate on bar close only, forming bars never trigger, replay steps do not trigger alerts, and a `Once` rule is disabled after its first trigger. Check the rule is enabled and its missed-while-closed policy. |

## 18. Still to be confirmed after the app shell merges

The following UI-level details are taken from the approved plan, wireframes and accessibility spec and will be verified against the running app before the beta release: exact menu labels and pane commands; Add-indicator popover and inline settings layout; text-drawing editor key behaviour; replay start popover wording; Export PNG/CSV menu items; Settings tab contents; first-run seeding of watchlists and the demo chart; shortcut behaviour in the running shell; UIA exposure. Crate-level behaviour (data, studies, drawings engine, alerts/webhooks, replay, storage, adapters) is merged and covered by the test suite.
