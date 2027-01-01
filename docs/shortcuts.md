# OChart keyboard shortcuts (Phase B2 app: shell, studies, drawings, exports, alerts, replay, live feeds)

> Status: matches the merged desktop app at workspace version `0.1.0-beta.1`: M0-M8 plus the
> merged upgrade run (issues #54-#58, PRs #59-#63) and the issue #64 QA follow-up (micro-price
> display, Chart settings focus/Esc, packaging target dir, docs truth pass) plus the full drawing
> tool set, restyle properties dialog, per-symbol drawings and favourites toolbar (issue #68). This file separates what the
> `ochart-ui` toolkit implements for every widget from the commands the app registers in the
> command registry (`ochart::commands::command_specs`), which are the commands shown in the
> command palette (`Ctrl+K`), and the context-sensitive replay keys handled by the app while
> replay is active. Update this file whenever a command spec changes.

## Built into the UI toolkit (`ochart-ui`)

These keys are handled by the toolkit itself and apply to every app dialog and widget:

| Key | Built-in behaviour |
|---|---|
| `Ctrl+K` | Open or close the command palette (closes the palette when already open; ignored while another modal is open). |
| `Esc` | Close the command palette, dropdown, menu, context menu or (dismissible) modal; layered popups close one layer at a time (an open dropdown popup first, then its modal); revert the focused text/numeric field first; in the chart area cancel a pending drawing preview (including Path vertices or a Brush stroke) and return the active tool to Select. `Esc` never closes the main window. |
| Menu / dropdown keys | `Space`/`Enter`/`Down` opens a popup; `Up`/`Down`/`Home`/`End` navigate; `Enter`/`Space` activates; `Esc` closes without choosing; `Tab` leaves and closes it. |
| Text field keys | `Left`/`Right` (with `Ctrl`: by word), `Home`/`End`, `Shift`+arrows or click-drag selects, `Ctrl+A` select all, `Ctrl+C`/`Ctrl+X`/`Ctrl+V` copy/cut/paste, `Backspace`/`Delete` (with `Ctrl`: by word), `Ctrl+Z`/`Ctrl+Y` text undo/redo, `Enter` submits, `Esc` reverts the buffer to its value on focus. |
| Numeric input keys | `Up`/`Down` step (`Shift`: x10), `+`/`-` buttons step, `Enter` commits (clamped to range), `Esc` reverts. |
| Virtual list keys | `Up`/`Down`, `PageUp`/`PageDown`, `Home`/`End`, `Enter` activate. |
| Modal focus | `Tab`/`Shift+Tab` cycle focus inside a modal (focus is trapped and restored on close); clicking the scrim or the title-bar close button closes a dismissible modal. |
| Toast | Clicking a toast action (for example **Undo** or **Dismiss**) runs that action; toasts are suppressed while a modal is open so they cannot cover dialog controls. |

While a text or numeric field is focused, single-key shortcuts are suppressed; only `Ctrl`/`Alt`
chords and function keys fire, and editing chords are consumed by the field first. A modal
suppresses global app shortcuts while it is open.

## App-registered global commands

Every row below is a `CommandSpec` registered by the app and appears in the palette:

| Shortcut | Command id | Behaviour |
|---|---|---|
| `Ctrl+Shift+S` | `app.search_symbol` | Open the centred multi-source symbol search popup (same as clicking a pane-header symbol or typing a printable character with the chart focused). Esc closes it and restores focus. |
| `Ctrl+O` | `app.import` | Open the Import data dialog. |
| `Ctrl+Shift+E` | `app.export` | Open the Export and import dialog (PNG, CSV, workspace export/import). |
| `Ctrl+Shift+A` | `app.alerts` | Open the Alerts dialog on the Rules tab (rule list, enable/edit/delete, re-arm). |
| `Ctrl+,` | `app.settings` | Open Settings. |
| - | `app.chart_settings` | Open the Chart settings dialog (also the top-bar **Chart settings** button and the **Chart settings...** button inside Settings); no default shortcut. |
| `F1` | `app.about` | Open About OChart (version, licences, adapter notices, copy diagnostics). |
| `Ctrl+S` | `app.save_snapshot` | Enqueue a workspace snapshot on the background persistence worker; the status strip shows `Autosave: Saving...` and **Workspace saved** appears when acknowledged. |
| `Ctrl+Z` | `app.undo` | Undo the most recent view, drawing or study edit (200 retained steps). |
| `Ctrl+Y` | `app.redo` | Redo the most recently undone edit. |
| `Ctrl+Shift+T` | `app.toggle_theme` | Toggle dark / light (from high contrast returns to dark). |
| `Ctrl+B` | `app.toggle_watchlist` | Show or hide the right-side watchlist column (the chart expands into the freed width). |
| `Ctrl+=` | `app.zoom_in` | Zoom the active pane's time scale in. |
| `Ctrl+-` | `app.zoom_out` | Zoom the active pane's time scale out. |
| `Ctrl+0` | `app.reset_view` | Reset the active pane's default bar width and auto price scale. |
| `1`-`9`, `0`, `,` (chart focused, no modifiers) | — | Open the grouped timeframe entry box (seeded with the typed digit; `,` opens an empty search). Type a validated interval such as `7m`, `2h`, `1D`, `10T` or `10R` and press **Enter** to apply; invalid or unsupported input shows an inline error. |

Other global commands without default shortcuts (reachable from the palette and buttons):

- `app.chart_settings` **Open chart settings** (left tabs Symbol, Status line, Scales and lines, Canvas; colour picker with presets/hex/opacity; live preview with OK/Cancel/Reset defaults).
- `app.studies` **Studies panel (active pane)**; `app.diagnostics` **Compute diagnostics...**;
  `studies.toggle_swarm` **Studies: toggle compute swarm**; `studies.compare` **Studies: compare
  swarm vs single**; `app.palette` **Command palette**.
- `app.theme_dark`, `app.theme_light`, `app.theme_high_contrast`.
- `app.layout_single`, `app.layout_vertical`, `app.layout_horizontal`, `app.layout_grid`
  (shortcuts in the table below).
- `app.notifications` **Notification center** (Alerts dialog, Notifications tab; marks entries
  read); `alert.new` **Alerts: new rule...** (rule editor).
- `app.replay` **Replay: start or play/pause** (opens the replay start dialog when inactive,
  toggles play/pause when active); `replay.exit` **Replay: exit replay**;
  `replay.toggle` **Replay: play/pause**; `replay.step` **Replay: step forward one bar**.

## Alerts dialog keys

| Key / widget | Action |
|---|---|
| `Ctrl+Shift+A` | Open Alerts (Rules tab). |
| Tabs (`Rules`, `History`, `Notifications`) | Click a tab, or focus the tab strip and use `Left`/`Right`/`Home`/`End` + `Enter`/`Space` (toolkit tabs). Opening Notifications marks entries read. |
| **New rule** | Open the rule editor modal (traps focus; `Esc` or **Cancel** closes and wipes the secret draft). |
| Rule enable switch | `Space`/`Enter` toggles evaluation on/off; the baseline stays warm and crossings are logged as disabled, never triggered. |
| **Edit** / **Delete** | Open the editor for that rule / delete the rule and prune its DPAPI secret blob when unused. |
| **Re-arm** | Clear the `Once` exhaustion flag so the next crossing triggers again. |
| **Clear history** / **Mark all read** / **Clear** | Empty the History log (rules and dedupe keys stay) / mark notification entries read / clear the in-app notification list. |
| Alert toast **View** | Opens the Alerts dialog on the Notifications tab. |

## Replay keys and controls

| Key | Action |
|---|---|
| Top-bar **Replay** / `app.replay` | Inactive: open **Start replay** (pane active at start). Active: toggle play/pause. |
| Start dialog | Mode dropdown (`First bar`, `Current last bar`, `Date, Unix ms or bar #`), date/bar input, **Start replay** (`Enter` in the input), **Cancel** (`Esc`). Invalid input shows an inline error and keeps the dialog open. |
| Replay bar **Play/Pause** button / `Space` | Play or pause the elapsed-time scheduler. `Space` applies when no text field, dropdown, tab, slider, list or focused button consumes it (a focused button is activated by the toolkit instead). |
| **Step forward** / `Right` | Reveal exactly one more bar (unless a text field, dropdown, tab, slider or list has focus). |
| **Step back** / `Left` | Hide the cursor bar (never below the first bar). |
| Speed dropdown / `Up` / `Down` | `1x`, `2x`, `5x`, `10x`, `50x` presets; one bar per second at 1x. Speed changes reveal due bars first and never skip or duplicate. |
| **Jump** input + **Jump** | `YYYY-MM-DD` (UTC midnight), Unix epoch ms (10+ digits) or a 1-based bar number; clamped to the loaded series; invalid input shows a notice and leaves the cursor unchanged. `Enter` in the input jumps. |
| **Exit replay** / `replay.exit` | Return to the live view, apply buffered live updates and clear the `REPLAY` chrome. |
| Auto-pause / buffering | Playback pauses itself at the last bar. `BUFFERING` is shown (and the cursor held) whenever the cursor catches up with the currently available bars. |

Replay keys only act while replay is active, no modal/palette/popup is open, and a drawing tool
other than Select is not armed (an armed drawing tool keeps `Left`/`Right` etc. for the chart).

### Layout shortcuts

| Shortcut | Command | Layout |
|---|---|---|
| `Ctrl+Shift+1` | `app.layout_single` | Single pane. |
| `Ctrl+Shift+2` | `app.layout_vertical` | Two panes stacked (draggable splitter). |
| `Ctrl+Shift+3` | `app.layout_horizontal` | Two panes side by side. |
| `Ctrl+Shift+4` | `app.layout_grid` | 2x2 grid of four panes. |

All four pane slots persist their symbol, timeframe and dataset source even when the current
layout hides a slot.

## Studies commands

| Command id | Palette label | Action |
|---|---|---|
| `studies.add.sma` | Add study: SMA | Add Simple Moving Average to the active pane (overlay). |
| `studies.add.ema` | Add study: EMA | Exponential Moving Average (overlay). |
| `studies.add.vwap` | Add study: VWAP | Volume Weighted Average Price (overlay). |
| `studies.add.bollinger` | Add study: Bollinger Bands | Bollinger Bands (three overlay plots). |
| `studies.add.rsi` | Add study: RSI | Relative Strength Index (own pane). |
| `studies.add.macd` | Add study: MACD | MACD (own pane, line + signal + histogram). |
| `studies.add.atr` | Add study: ATR | Average True Range (own pane). |
| `studies.add.stochastic` | Add study: Stochastic | Stochastic oscillator (own pane). |
| `studies.add.volume` | Add study: Volume | Volume + moving average (own pane). |

The same nine entries are in the top-bar **Indicator** menu (one click adds the study) and in
the **Studies** panel (dropdown + **Add**). Inside the panel each study row has **Up**, **Down**,
**Settings** and **Remove** buttons; add, remove, reorder and settings changes are undoable
(`Ctrl+Z`/`Ctrl+Y`). The study settings editor is keyboard operable with `Tab` between its
descriptor-driven inputs (numeric inputs with min/max/step, toggles, choice dropdowns), **Reset
to defaults**, **Cancel** (`Esc`) and **Apply** (`Enter` in a text/numeric field commits the
value; it does not apply the dialog). **Compute diagnostics...** opens the swarm log/cost panel
and its **Run comparison** button.

## Drawing commands

| Shortcut | Command id | Palette label / behaviour |
|---|---|---|
| `Ctrl+C` | `drawing.copy` | Copy the selected drawing(s). |
| `Ctrl+X` | `drawing.cut` | Cut the selected drawing(s). |
| `Ctrl+V` | `drawing.paste` | Paste copied drawings into the active pane shifted one bar later; pasted drawings become the selection. |
| `Ctrl+D` | `drawing.duplicate` | Duplicate the selected drawing(s) one bar later (unlocked, on top). |
| `Delete` / `Backspace` | `drawing.delete` | Delete the selected drawing(s) when no text/numeric field is focused. |
| `F2` | `drawing.edit_text` | Edit the text of the selected Text drawing (dialog; `Enter` applies). |
| `F3` | `drawing.properties` | Open the Drawing properties dialog for the selected drawing (colour hex/presets, opacity, width, line style, per-drawing lock/visible, text; Apply commits one undoable edit). |
| `F4` | `drawing.toggle_favourite` | Add the currently armed drawing tool to, or remove it from, the floating favourites toolbar (persisted in `app-prefs.conf`). |
| `Ctrl+L` | `drawing.lock` | Lock or unlock the selected drawing(s). |
| `Ctrl+Shift+]` | `drawing.bring_front` | Bring the selection to the front (top of z-order). |
| `Ctrl+Shift+[` | `drawing.send_back` | Send the selection to the back. |
| — | `drawing.raise`, `drawing.lower` | Raise / lower the selection one z-order step (palette). |
| — | `drawing.hide` | Hide the selected drawing(s) and clear the selection. |
| — | `drawing.show_all` | Show every drawing on the active pane again. |
| - | `drawing.unlock_all` | Unlock every drawing on the active pane. |
| - | `drawing.delete_all` | Remove all drawings on the active pane (palette **Drawing: remove all on pane**, or the chart context menu); one undoable edit. |
| - | `tool.select`, `tool.trend_line`, `tool.ray`, `tool.horizontal_line`, `tool.vertical_line`, `tool.rectangle`, `tool.fibonacci`, `tool.text`, `tool.measure`, `tool.circle`, `tool.path`, `tool.brush`, `tool.long_position`, `tool.short_position` | Select a drawing tool (same as the left drawing toolbar / favourites toolbar buttons). |

**Enter finishes a pending Path or Brush creation preview:** when the chart owns the key (no
text input, dropdown, menu or dialog is consuming Enter), `Enter` completes the Path/Brush with
its placed anchors and returns the tool to Select. A Path also finishes with a double-click or a
click near its first/last vertex (once at least two vertices exist); a Brush is created on
pointer release after a drag (a plain click without a drag discards it). While the focused
control is a button (for example the Path rail button just clicked), Enter activates that button,
which for the already-armed Path/Brush tool finishes the pending preview through the same path
instead of restarting it.

Locked drawings and hidden drawings cannot be hit-tested or edited; use **Unlock all** /
**Show all** (or the toolbar toggles) to make them editable again. The rail **HIDE** / **LOCK**
toggles act on the focused drawing(s) when something is selected and on every drawing in every
pane when nothing is selected; **HIDE** keeps the selection so clicking it again restores the
same drawings. Every drawing can also be locked, hidden, restyled or deleted individually from
the Drawing properties dialog or the context-menu **Lock drawing** / **Hide drawing** /
**Properties...** items.

**Delete / Backspace / context menu rules:** both `Delete` and `Backspace` are shortcuts of
`drawing.delete`. They only remove drawings when the command fires at the top level: while any
text or numeric field is focused (top-bar symbol search, drawing text dialog, alert/study/import/
export/settings fields) those keys edit the field, and while a modal dialog, the command palette,
a dropdown/menu popup or the chart context menu is open global shortcuts are suppressed. Clicking
the chart clears focus from a previously focused field, so `Delete`/`Backspace` then remove the
selected drawing(s).

Right-click on a chart pane: right-clicking a visible, unlocked drawing (front-to-back hit-test
with tolerance) selects it and opens the chart context menu with **Properties...** (`F3`),
**Lock drawing**/**Unlock drawing**, **Hide drawing**, **Delete drawing** (`Del`) and **Remove
all drawings**; right-clicking empty chart canvas offers **Remove all drawings** (the per-drawing
items disabled) when the active pane has drawings, and right-clicking a pane with no drawings
does nothing. `Esc` or a left click away closes the menu without changing the chart; clicking
**Remove all drawings** clears every drawing on the active pane (locked/hidden included) as one
undoable edit and shows a toast with **Undo**.

## Export and import commands

| Command id | Palette label | Behaviour |
|---|---|---|
| `export.png` | Export PNG (active pane) | Render the active pane on the export worker with the dialog options (1x/2x, include/exclude drawings) and write it via the WIC `ImageCodec`. |
| `export.csv` | Export CSV (active pane bars + studies) | Write the active pane's displayed bars and one column per study plot on the export worker. |
| `export.workspace` | Export workspace JSON | Write a pretty-printed, schema-validated workspace document of the current state on the persistence worker. |
| `import.open_dataset` | Open imported dataset in active pane | Load the last successfully saved dataset from the datasets folder as the active pane's series. |

The three export commands use the output paths typed in the Export and import dialog; when a
path is empty the dialog opens with an error entry. Workspace import is started from that
dialog (choose **Replace** or **Merge**, click **Import workspace...**, then confirm in the
modal; `Esc` cancels). **Browse...** buttons use the native Windows dialogs in the windowed
app.

## Command palette keys

| Key | Action |
|---|---|
| `Ctrl+K` | Open the palette (toolkit). |
| `Up` / `Down` | Move the selection (wraps). |
| `PageUp` / `PageDown` | Move by 8 rows. |
| `Home` / `End` | First / last match. |
| `Enter` | Run the selected command. |
| `Esc` | Close and restore focus. |
| Printable characters | Case-insensitive subsequence filter (for example `hc` finds Theme: High contrast, `fib` finds Tool: Fibonacci). |

## Symbol search popup

Open with the `Ctrl+Shift+S` shortcut, the palette command **Search symbol...**
(`app.search_symbol`), a click on the active pane header's symbol button, or by typing a
printable character while the chart is focused (the first character seeds the query).

| Input | Action |
|---|---|
| Typing | Filters rows live across all seven cached live sources by default: exact ticker first, then prefix, then substring over the ticker, description, display pair and base asset (separators ignored; `/`, `-`, `_` and space ignored, case-insensitive). The same ticker from different venues stays as separate rows. An empty query lists the full combined catalog without a 30-row cap. |
| Source / Market type dropdowns | Filter rows by source (`All sources` or one venue) and market type (`All types` or each type present: `Spot`, `Perp`, `Future`). A market filter that a newly chosen source does not offer clamps back to `All types`. A query or filter change resets the selection to the first row and scrolls to the top. |
| `Up` / `Down` | Move the selected row (clamped to the first/last row) and scroll it into view. |
| `PageUp` / `PageDown` | Move by one viewport of rows, clamped. |
| `Enter` | Load the selected row's exact venue and ticker into the active pane as one undoable edit (one feed cancellation, one reset, one history request) and close the popup. |
| `Esc` | Close the popup immediately (even with text typed) and restore focus to the button that opened it. When the Source or Market type dropdown is open, the first `Esc` closes that dropdown only and a second `Esc` closes the popup; `Esc` with focus on the results list closes the popup directly. The closing key/click never reaches the chart behind the popup (an armed drawing tool and pending drags are left untouched). |
| Mouse hover / click | Hovering a row selects it; clicking a row loads that venue + ticker. The mouse wheel scrolls the virtualized list (all cached rows, no 30-row cap). |
| Typing after clicking a filter or the list | Still appends to the query; click the search field to move the caret. |

When opened from the focused chart or the command, the search field is the modal's initial
focus; the top-bar **Symbol** dropdown remains the quick single-venue picker (`30` rows plus
its status/retry row). DEMO and imported datasets are not part of the popup.

## Text fields

Text fields appear in: the symbol search popup query, top-bar symbol search, Import dialog (file path, dataset name, six
optional column-mapping fields), Export and import dialog (PNG/CSV/workspace paths), the
drawing text dialog, the alert rule editor (trigger level, webhook URL, webhook signing
secret), the replay start dialog (date/bar input) and the replay bar (jump input). Their
editing keys are the toolkit keys listed at the top, so `Delete` and `Backspace` edit the field
and never delete drawings while that field is focused. In the Import dialog the file path is the
first focus stop, so the first `Esc` reverts that field and a second `Esc` closes the dialog.
`Enter` in the top symbol search opens the first matching symbol for the active venue, while
an empty or whitespace-only query is a no-op (the active symbol stays selected); `Enter`
in the import file path or dataset name runs the import; `Enter` in the replay start/jump
inputs starts/jumps; `Enter` in the webhook URL or secret field does not save the rule
(`Tab` to **Save rule** and press `Enter`/`Space`). The webhook secret never appears in
semantics/history after saving; the draft is cleared when the editor closes.

## Numeric inputs

Numeric inputs appear in Settings (swarm workers 1-16, swarm budget 100-1,000,000 units) and in
the study settings editor for integer and floating-point descriptor inputs (bounds and step
come from the descriptor). `Up`/`Down` step, `Enter` commits the clamped value, `Esc`
reverts; changing a study input revalidates the draft immediately.

## Charts

| Input | Action |
|---|---|
| Mouse move over the plot | Crosshair whose vertical line and time-axis tag snap to the nearest bar-slot centre, including extrapolated empty slots to the right of the last candle (left of the data clamps to slot 0); the horizontal line and price-axis tag follow the cursor freely and show a `+` prefix while free. The pane header OHLC readout, bottom status OHLC/change and crosshair-aware study legend follow the hovered bar (values before warmup show `--`) while over existing bars, and return to the latest bar over empty slots, after the pointer leaves the chart, on the window mouse-leave event, or on focus loss. Hold `Ctrl` to snap the crosshair price to the nearest OHLC of the bar under the pointer (empty slots have no candle and stay free); releasing `Ctrl` returns to the free price and tag at the same pixel immediately (no mouse move needed). |
| Left drag on empty plot (Select tool) | Pan the visible bars and price range 1:1 with the pointer; pointer capture keeps panning while the pointer leaves the chart/window. |
| Mouse wheel | Zoom time around the pointer (10% per notch). |
| `Ctrl` + wheel | Zoom the price axis of the pane around the cursor price (switches that pane to a manual scale). |
| `Shift` + wheel | Pan horizontally (positive delta = older bars). |
| Drag bottom time axis | Stretch (drag right) / compress (drag left) the time scale around the press position without panning; reveals `<`, `>`, `-`, `+` and `Reset` controls at the right end of the time axis (`<`/`>` scroll 10 bars older/newer and stay visible for repeated clicks). Double-click the time axis to fit all bars. |
| Drag right (or left) price axis | Stretch (drag up) / compress (drag down) that pane's price scale and turn `Auto` off (`A` badge inactive); other panes stay independent. Double-click the price axis to re-enable auto-fit. |
| Click `A` / `L` badge on the price axis | Toggle auto price fitting / logarithmic price mapping on that pane; active badges are filled with the theme accent. Always visible at the bottom of each price axis. |
| Right-click the price axis | Open the price-scale menu: **Auto**, **Lock price to bar ratio**, **Invert scale** (`Alt+I`), **Regular**, **Percent** (`Alt+P`), **Indexed to 100**, **Logarithmic** (`Alt+L`), **Move scale to left** (or **Move scale to right** when left), **Labels and lines settings...**. |
| Double-click inside a plot (Select tool, empty space) | Maximize that pane (sole visible pane); double-click again to restore the previous layout. Also available as `Alt+Enter`. Double-clicking a drawing is left to drawing tools. |
| `ArrowLeft` / `ArrowRight` | Move the chart 1 bar older / newer (when no drawing is selected and replay is inactive). |
| `Ctrl` + `ArrowLeft` / `ArrowRight` | Move 10 bars older / newer. |
| `Ctrl` + `ArrowUp` / `Ctrl` + `ArrowDown` | Zoom in / out. |
| `Alt+Shift+ArrowLeft` / `Alt+Shift+ArrowRight`, `Home` / `End` | Jump to the first / last bar. |
| `Alt+R` / `Ctrl+0` | Reset the whole chart view (default bar width, auto price scales). |
| `Alt+L` / `Alt+I` / `Alt+P` | Toggle logarithmic scale / invert scale / percent labels on the active pane. |
| `Alt+D` | Toggle the right-side Object tree / Data window panel (`app.object_tree`). |
| `Alt+W` | Add the active pane's DEMO symbol to the local watchlist (`app.watchlist_add`); live-venue symbols show an honest v1 limitation toast. |
| `Alt+Enter` | Maximize / restore the active pane (same as plot double-click). |
Drawings are bound to the pane slot they were drawn on and persist in the workspace document as
data-space anchors (UTC milliseconds + price, prices rounded to four decimals on save). Invalid
saved drawing or study records are skipped with a visible recovery notice and Details dialog.

## Watchlist

| Input | Action |
|---|---|
| Click row / `Up` / `Down` | Open that symbol in the active pane (loads demo history on the worker). |
| `PageUp` / `PageDown` / `Home` / `End` | Move selection by viewport / first / last. |
| `Enter` | Activate the selected symbol. |
| Candidate dropdown + **Add** | Add a demo symbol; removing shows an **Undo** toast. |

## Tab order and visible focus

- `Tab` / `Shift+Tab` traverse the shell in build order: top bar (search, Venue, Symbol,
  Timeframe, Indicator menu, Layout menu, Replay, Alerts, Notification center, Studies, Export
  and import, Chart settings, command palette, Settings); the left drawing toolbar (9 tool
  buttons, MAG/HIDE/LOCK toggles, Undo, Redo, Delete); the chart column (each visible pane
  header starts with a focusable symbol button that opens the symbol search popup, plus the
  replay bar controls when replay is active: play/pause, step back, step forward, speed, jump
  input, Jump, Exit replay); the right watchlist when shown (candidate dropdown, Add, Remove,
  virtual list); the status strip (timezone dropdown, Recovered button when present); and the
  open modal (focus is trapped inside the modal and restored when it closes; the symbol search
  popup starts on its query field, then the source and market dropdowns, then the results
  list).
- Keyboard focus draws the toolkit's dual focus ring; pointer focus shows the caret/selection in
  text fields. All core flows (import, export, workspace transfer, studies, drawings, layouts,
  themes, snapshots, alerts, replay, venue/symbol selection) are reachable from the keyboard.
- Top-bar **Replay**, **Alerts**, **Notification center**, **Studies**, **Export and import**
  and **Chart settings** are icon buttons with tooltips and accessible names. `Ctrl+K` is shown in the palette tooltip
  instead of a permanent text hint.
- Live venue selection is keyboard operable through the Venue dropdown (options: `DEMO` and the
  seven wave-1 venue codes), the Symbol dropdown filtered by the top-bar search field, and the
  centred symbol search popup across all seven sources (filters, source badges, descriptions
  and market-type badges exposed as semantics; `Enter` in the popup loads that exact venue and
  ticker).
- The symbol search popup's `Enter` loads the active pane only; opening the row in a new split
  pane (`Ctrl+Enter` in the design target) is not implemented.

## TradingView parity shortcuts (2027-01-01, issue #140)

Implemented for the chart interaction pass (P1-07..P1-13):

- `A` / `L` badges on each price axis: auto-scale and logarithmic toggle (plain letter keys open
  symbol search on TradingView; `a` is **not** an auto-scale key).
- `Alt+D` opens the Object tree / Data window panel.
- `Alt+Enter` and double-clicking empty plot space maximize/restore the active pane.
- `<` / `>` time-axis scroll buttons (alongside `-`, `+`, `Reset`) appear after a time-axis drag.

Explicitly **unavailable in v1** (documented, not bound to inert controls):

- `Alt+G` (Go to date dialog) and dedicated date-range picker buttons; first/last bar navigation
  uses `Alt+Shift+Left`/`Right` and `Home`/`End` instead.
- `Alt+Click` maximize/minimize alternative (use plot double-click or `Alt+Enter`).
- `Ctrl+Double-click` as a distinct pane collapse/expand gesture (plain plot double-click already
  maximizes/restores the pane in Select mode).
- `Shift+F` fullscreen (windowed desktop fullscreen is not implemented in v1).
- Any letter key switching the symbol immediately (letters open the symbol search popup; `Enter`
  loads the highlighted result) and any number/Comma key switching the interval immediately
  (they open the grouped interval menu seeded with the typed digits).
- Weak magnet is selectable in the Magnets flyout; the crosshair Ctrl snap uses Strong magnet
  sensitivity (weak-magnet crosshair distance threshold is engine-only). **Snap to indicators**
  is explicitly disabled with a v1-unavailable note (no snapping logic).

## Not yet implemented

An in-app shortcuts screen remains a follow-up; see [docs/accessibility.md](accessibility.md).

## Drawing UX shortcuts (2026-12-31 parity, issue #127)

The left rail exposes 19 category buttons with `>` flyouts covering all 102 tools from
`DrawingTool::ALL_TOOLS` (93 persisted tools + 9 cursor modes). Flyouts show the bound shortcut in
the menu item's accessibility description and on the right of the row.

| Key / gesture | Action |
|---|---|
| `Alt+T` | Arm Trendline. |
| `Alt+H` | Arm Horizontal line. |
| `Alt+J` | Arm Horizontal ray. |
| `Alt+V` | Arm Vertical line. |
| `Alt+C` | Arm Crossline. |
| `Alt+F` | Arm Fib retracement. |
| `Alt+N` | Arm Text. |
| `Alt+Shift+R` | Arm Rectangle. |
| `Ctrl+Alt+H` | Hide/show all drawings on the active pane. |
| `Shift` + two clicks (Select mode, empty plot) | Temporary Measure readout (price change, %, bars, duration); a normal click clears it. No persisted ruler drawing. |
| `Shift` during creation / handle resize | Constrain trendline/channel to 45°/horizontal, Rectangle/Ellipse/Circle to a square/circle, and Gann tools to fixed increments. |
| `Shift` + drag a drawing body | Lock movement to the dominant horizontal or vertical axis. |
| `Ctrl` + click | Toggle drawing(s) in the multi-selection. |
| `Ctrl` held at pointer-down + drag past click threshold | Clone the selected drawing(s) (single or multi-selection) in place and drag the clones (undoable). Pressing `Ctrl` mid-drag instead snaps the original drawing(s) to OHLC without cloning. `Ctrl`+click without dragging still toggles multi-selection. |
| `Ctrl+C` / `Ctrl+V` / `Ctrl+D` | Copy / paste / duplicate selected drawings. |
| `Delete` / `Backspace` / middle-wheel click | Delete selected drawing(s) or the drawing under the middle-wheel click. |
| `ArrowLeft` / `ArrowRight` / `ArrowUp` / `ArrowDown` (with a drawing selected) | Nudge the selection by 1 bar horizontally or 1 min price tick vertically (undoable). When no drawing is selected, arrows navigate the chart. |
| `F4` | Add or remove the armed tool from the floating favourites toolbar. |
| `Ctrl` (held) | Temporarily engage Strong magnet snapping on top of the persistent Off/Weak/Strong mode. |
| Eraser cursor drag / `Ctrl` + Eraser drag | Erase drawings under the stroke / partially erase or cut variable-anchor paths, brushes and polylines. |
| `Esc` | Cancel pending creation, clear the temporary measure and zoom-rectangle selection, and return to Select. |

`tool.<storage id>` commands exist for all 102 tools (including cursor modes and Eraser) and appear
in the command palette (`Ctrl+K`). New commands without default shortcuts: `app.object_tree`
(Object tree / Data window panel), `app.magnets` (Magnets flyout), `app.zoom_in_rect` (Zoom in by
dragging a rectangle), `drawing.keep` (Keep drawing), `drawing.hide_all` (`Ctrl+Alt+H`).