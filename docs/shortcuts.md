# OChart keyboard shortcuts (Phase A app shell)

> Status: matches the Phase A desktop shell shipped with issue #23 part 1. Every shortcut listed
> here is registered in the `ochart-ui` command registry (`ochart::commands::command_specs`) and
> appears in the command palette (`Ctrl+K`). The palette itself and all shortcuts are also
> documented in the in-app Settings dialog (future) and this file must be updated whenever a
> command spec changes.

## Global commands

| Shortcut | Command | Behaviour |
|---|---|---|
| `Ctrl+K` | Command palette | Opens the searchable command palette (built into `ochart-ui`). Type to filter registered commands; `Enter` runs the highlighted command. |
| `Ctrl+O` | Import data... | Opens the Import dialog. |
| `Ctrl+,` | Open Settings | Opens the Settings dialog. |
| `F1` | About OChart | Opens the About dialog (version, licences, adapter notices, diagnostics copy). |
| `Ctrl+S` | Save workspace snapshot | Writes the journal record and an atomic workspace snapshot immediately. |
| `Ctrl+Z` | Undo | Reverts the most recent undoable view edit (symbol, timeframe, layout, watchlist add/remove). |
| `Ctrl+Y` | Redo | Reapplies the most recently undone edit. |
| `Ctrl+Shift+T` | Toggle dark / light theme | Switches between the dark and light palettes (from high contrast it returns to dark). |
| `Ctrl+B` | Toggle watchlist | Shows or hides the left watchlist column. |
| `Ctrl+=` | Zoom in active pane | Zooms the active pane's time scale in. |
| `Ctrl+-` | Zoom out active pane | Zooms the active pane's time scale out. |
| `Ctrl+0` | Reset active chart view | Restores the default bar width and auto price scale for the active pane. |
| `Esc` | Cancel | Closes the command palette/dropdown/menu/modal, reverts an edited field first, or (on the chart) cancels a pending drawing and returns the active tool to Select. `Esc` never closes the main window. |

Save, snapshot and undo history:

- `Ctrl+S` always snapshots the current view (preferences, watchlist, layout, pane symbols and
  timeframes, plus the Phase A settings sidecar in the workspace directory).
- Other edits are autosaved to the workspace journal after a 250 ms debounce and snapshotted
  automatically every 30 seconds while editing; closing the window flushes a final snapshot.
- The undo stack retains 200 edits (more than the required 100); a new edit clears the redo stack.

## Layout shortcuts

| Shortcut | Command | Layout |
|---|---|---|
| `Ctrl+Shift+1` | Layout: Single pane | One full-size chart pane. |
| `Ctrl+Shift+2` | Layout: 2 panes vertical | Two panes stacked top/bottom with a draggable splitter. |
| `Ctrl+Shift+3` | Layout: 2 panes horizontal | Two panes side by side with a draggable splitter. |
| `Ctrl+Shift+4` | Layout: 4 panes grid | 2x2 grid of panes. |

Each layout also has a checkable item in the top-bar **Layout** menu. Newly visible panes load
their deterministic demo history on the background worker. Switching layouts and panes is
undoable (`Ctrl+Z`).

## Command palette

| Key | Action |
|---|---|
| `Ctrl+K` | Open or close focus into the palette. |
| `Up` / `Down` | Move the selection (wraps). |
| `PageUp` / `PageDown` | Move the selection by 8 rows. |
| `Home` / `End` | Jump to the first / last match. |
| `Enter` | Run the selected command. |
| `Esc` | Close and restore focus. |
| Printable characters | Filter commands by case-insensitive subsequence match (for example `hc` or `contrast` finds **Theme: High contrast**). |

## Text fields (search, import path, dataset name, settings inputs)

| Key | Action |
|---|---|
| `Tab` / `Shift+Tab` | Leave the field (moves the focus stop). |
| `Left` / `Right` | Move the caret (with `Ctrl`: by word). |
| `Home` / `End` | Line start / end. |
| `Shift` + arrows / click | Extend the selection. |
| `Ctrl+A` | Select all. |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy / cut / paste (single-line fields strip line breaks). |
| `Backspace` / `Delete` | Delete selection or character (with `Ctrl`: by word). |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo text edits inside the field. |
| `Enter` | Submit (`Enter` in the top symbol search opens the first matching demo symbol; in the import dialog it runs the import). |
| `Esc` | Revert the field to its value when focus was gained and cancel the edit; in a dialog a focused text field consumes this first `Esc`, so press `Esc` again to close the dialog (for example the Import dialog opens with focus in the file path field). |

While a text or numeric field is focused, single-key character shortcuts are suppressed by the
toolkit; only `Ctrl`/`Alt` chords and function keys fire, and editing chords are consumed by the
field first.

## Numeric inputs (swarm placeholders in Settings)

| Key | Action |
|---|---|
| `Up` / `Down` | Step by the field step (`Shift`: step x10). |
| `+` / `-` buttons | Step by the field step (`Shift`: step x10). |
| `Enter` | Commit the typed value (clamped to the valid range). |
| `Esc` | Revert to the committed value. |

## Charts

Charts are rendered from the OChart engine display list inside the active pane's chart area.

| Input | Action |
|---|---|
| Mouse move over the plot | Crosshair with snapped bar time/price; pane header OHLC readout follows the hovered bar. |
| Mouse wheel | Zoom time around the pointer on the pane under the cursor. |
| `Ctrl` + wheel | Zoom the price axis of the pane under the cursor (switches it to a manual scale). |
| Left drag on the plot (Select tool) | Pan the visible bars. |
| Click a pane body or header | Make that pane active (accent bar + selected header fill + engine outline). |
| Drawings tool + clicks | The 8 drawing tools on the right rail create engine drawings (two-click tools arm a preview; `Shift` constrains trend line/ray angles to 45 degrees). After a drawing is placed the tool returns to Select; `Esc` cancels a pending preview. |
| `Delete` tool button | Deletes the selected drawing. |
| Magnet toggle | `Settings -> Magnet snap` or the rail `MAG` toggle; snaps drawing anchors and crosshair price to OHLC values. |

## Watchlist

| Input | Action |
|---|---|
| Click row / `Up` / `Down` | Select a row and open that symbol in the active pane. |
| `PageUp` / `PageDown` / `Home` / `End` | Move the selection by viewport / first / last (the list is virtualized; only visible rows plus four overscan rows are built). |
| `Enter` | Open the selected symbol in the active pane. |
| Candidate dropdown + **Add** | Add a demo symbol to the watchlist. |
| Trash icon button (enabled when the active symbol is listed) | Remove the active symbol; a toast offers **Undo**. |

## Menus, dropdowns and dialogs

| Input | Action |
|---|---|
| `Space` / `Enter` / `Down` on a dropdown or menu button | Open the popup. |
| `Up` / `Down` / `Home` / `End` | Navigate popup items (disabled items skipped). |
| `Enter` / `Space` | Activate the highlighted item. |
| `Esc` | Close the popup without choosing. |
| `Tab` | Leaves a popup and closes it. |
| `Tab` / `Shift+Tab` in a modal | Cycle focus inside the dialog (focus is trapped; focus returns to the invoking control on close). |
| `Esc` or the title-bar close button in a modal | Close a dismissible dialog (from a focused text field, press `Esc` twice; the command palette and any modal suppress global shortcuts while open). |

## Tab order and visible focus

- `Tab` / `Shift+Tab` traverse every focusable control in build order: top bar (search, symbol,
  timeframe, Indicator menu, Layout menu, Replay, Alerts, command palette, Settings), watchlist
  (candidate dropdown, Add, Remove, virtual list), pane controls, the right tool rail (9 tool
  buttons, MAG/HIDE/LOCK toggles, Undo, Redo, Delete), status bar (timezone dropdown, recovery),
  and the open dialog.
- Focus is always visible: keyboard focus draws the toolkit's dual focus ring (2 DIP inner +
  2 DIP outer) around the focused control; pointer focus shows caret/selection in text fields.
- All core Phase A flows are reachable from the keyboard: open/close dialogs and the palette,
  change theme, switch layouts, toggle the watchlist, save, undo/redo, zoom/reset charts, select
  drawing tools and submit imports.

## Reserved for Phase B

Shortcuts and commands planned for the next phase (not active in this build): `Ctrl+Shift+A`
new alert, `Ctrl+Shift+R` replay entry, replay transport keys (`Space`, arrows, `Home`/`End`),
drawing copy/paste/duplicate, study settings shortcuts, and CSV/PNG export shortcuts. Placeholder
buttons for Indicators, Replay and Alerts are present in the top bar and explain that status.
