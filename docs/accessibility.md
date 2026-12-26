# OChart Accessibility

> **Status (2026-12-26, merged M0-M8 tree; workspace version `0.1.0-beta.1`, not tagged/released):** the accessibility **specification** is complete ([docs/design/accessibility.md](design/accessibility.md), with token values in [docs/design/tokens.md](design/tokens.md) and layouts in [docs/design/wireframes.md](design/wireframes.md)). The **own UI toolkit `ochart-ui` is merged** (issue #22, PR #42: focus routing and dual focus ring, widget/dialog/menu/palette semantics tree, four themes with WCAG contrast unit tests, reduced-motion spinner handling, headless interaction/golden tests - see [docs/ui-toolkit.md](ui-toolkit.md)). The **native app shell Phase A is merged** (issue #23 part 1, PR #44) and **Phase B1/B2 app features are merged** (issue #23 part 2a/2b): the real window and shell (top bar with Venue/Symbol search/pickers and Chart settings button, left drawing toolbar, chart panes, right watchlist, replay bar, status strip with OHLC + signed change), Settings/Chart settings/Import/About/Alerts/alert editor/Replay start dialogs, command palette, the registered keyboard shortcut set and Tab order, **alerts** (rules, History, notification center, toasts), **replay** controls and **live venue selection** are in the executable (`apps/ochart/tests/`), with **27 CPU goldens**. The **Windows UIA provider bridge** (issue #47, PR #48; see [docs/uia.md](uia.md)) is now **wired into the app window loop**: shell semantics are flattened to a `UiaTree` each frame, pushed on change and Invoke/Toggle/Select/SetValue/Focus requests are dispatched to the same handlers as pointer/keyboard input, covered by headless tests (`apps/ochart/tests/uia_flows.rs`). The **centred multi-source symbol search popup** (issue #69) is implemented: it opens from the focusable pane-header symbol button, the `Ctrl+Shift+S` shortcut (design-target shortcut now bound to `app.search_symbol`), the palette command **Search symbol...**, or by typing a printable character while the chart is focused; it traps focus on the query field, exposes Source/Market type dropdowns, a virtualized list of rows (ticker, description, market-type badge, source name + OChart vector badge) and a result/refresh summary in semantics, supports keyboard and pointer selection plus wheel scrolling, loads that exact venue + ticker on Enter/click, and closes on Esc with focus restored. **Still pending:** keyboard chart crosshair navigation, the in-app shortcuts screen, symbol-search `Ctrl+Enter` split-pane open, system high-contrast colour mapping, app-wide reduced-motion/theme parity, and the **full manual accessibility pass against the running app** (Narrator / Accessibility Insights, keyboard-only walkthrough, focus and grayscale audits, DPI/text-scale snapshots) - so no formal accessibility sign-off has been recorded yet. This file is the app-level summary: target, implemented shortcuts vs design target map, focus, UIA semantics status, reduced motion, high contrast, known gaps and the verification checklist that the M8 pass must record. Details and measured contrast values live in the design spec.

## 1. Target and principles

- **Target:** WCAG 2.2 AA for app chrome and core flows, plus the M3/M8 exit criteria: core flows work keyboard-only with visible focus, and Windows UI Automation exposes buttons, text fields, tabs and lists.
- Charts stay a visual medium, but every chart fact used by core flows (symbol, timeframe, OHLC readout, feed state, alert lines, studies) is also available as text and through keyboard navigation.
- **Principles:** keyboard-first (no mouse-only action); focus is always visible; state is never conveyed by color alone; motion is never required for meaning; built-in high-contrast themes are first-class; text survives 225% scaling and 200% DPI without clipping; screen-reader names are concrete.
- **Documented exceptions:** splitter and overlay-scrollbar pointers are thinner than 24 DIP but have full keyboard alternatives (focusable splitters resized with arrow keys; lists support arrows/PageUp/PageDown/Home/End and UIA ScrollPattern). Disabled controls are exempt from contrast and always expose `enabled = false` in UIA. Windows contrast-theme color mapping is best-effort; built-in HC palettes are the tested target.

## 2. Keyboard map

### 2.1 Implemented shortcuts (source of truth: [docs/shortcuts.md](shortcuts.md))

The merged app registers every active shortcut in `ochart::commands::command_specs` and lists it in the command palette; replay transport keys (`Space`, `Left`/`Right`, `Up`/`Down`) are context-sensitive app keys handled only while replay is active. The authoritative, verified table (including alerts and replay controls, command palette navigation, text/numeric field editing, charts, watchlist, menus/dialogs, Tab order and focus) is **[docs/shortcuts.md](shortcuts.md)**. Summary of the global keys:

| Shortcut | Action |
|---|---|
| `Ctrl+K` | Command palette (fuzzy-filter registered commands; `Up/Down/PageUp/PageDown/Home/End`, `Enter` runs, `Esc` closes) |
| `Ctrl+O` | Import data... |
| `Ctrl+Shift+E` | Open Export and import (PNG, CSV, workspace export/import) |
| `Ctrl+Shift+A` | Open the Alerts dialog (Rules tab) |
| `Ctrl+,` | Open Settings |
| `F1` | About OChart (version, licences, adapter notices, **Copy diagnostics**) |
| `Ctrl+S` | Save workspace snapshot immediately |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo view, drawing and study edits (200 entries) |
| `Ctrl+Shift+T` | Toggle dark / light theme |
| `Ctrl+B` | Toggle watchlist |
| `Ctrl+Shift+1`..`4` | Layout: single pane, 2 vertical, 2 horizontal, 4-pane grid |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Zoom in / zoom out / reset active chart view |
| `Esc` | Cancel topmost layer (palette/dropdown/menu/modal, edited field first, pending drawing -> Select); never exits the app |
| `Alt+F4` / window close | Exit (flushes a snapshot) |

The app also has: a command palette whose selection is exposed in the semantics tree; dialog focus traps and focus restore; dual focus ring on keyboard focus; text fields that suppress single-key shortcuts while focused; `Ctrl`+wheel price zoom and wheel zoom / drag pan on charts; drawing copy/paste/duplicate/edit/lock/z-order, study add/settings/diagnostics and export commands; the Settings dialog with Theme, display timezone, magnet snap, reduce motion, alert sound, local webhook opt-in, swarm concurrency/budget/mode and export defaults plus the **Chart settings** dialog (left vertical tab list exposed as a `TabList` with `Tab` children: Symbol candle colours + part visibility switches, Status line OHLC + display timezone, Scales and lines, Canvas; every colour row opens a nested colour picker modal with preset swatch buttons, validated hex field, opacity slider/numeric input and **Use theme default**); alerts dialogs (rule editor with masked webhook secret, History, notification center); the replay start dialog and replay bar; studies panel/settings/compute diagnostics; Export and import dialog; and live venue/symbol pickers. `Ctrl+Shift+E` opens Export and import. **Still open** (listed at the end of `docs/shortcuts.md`): keyboard chart crosshair navigation and an in-app shortcuts screen; the command palette lists registered commands (it does not implement the `>`/`@`/`#` prefix modes or symbol/settings search sections from the M0 target).

### 2.2 M0 design-spec keyboard map (target; where it differs from `docs/shortcuts.md`, the implemented map wins)

> This section preserves the original M0 design target for traceability. It is **not** the current shortcut reference: for example the app binds `F1` to About (not Settings > Shortcuts), `Ctrl+O` to Import, `Ctrl+Shift+E` to Export and import, `Ctrl+Shift+A` to the Alerts dialog, replay has no `Ctrl+Shift+R` default and keyboard chart crosshair navigation is not implemented. Use section 2.1 and [docs/shortcuts.md](shortcuts.md) for what ships.

**Rules**

- Global shortcuts use modifiers (`Ctrl`, `Ctrl+Shift`). Single-key shortcuts fire only when focus is in a non-editable region (chart pane, watchlist list) and never while a text/numeric input, select popup or IME composition is active.
- Text fields keep native editing: arrows, `Home/End`, `Shift`+arrows selection, `Ctrl+Left/Right` word jumps, `Ctrl+A`, `Ctrl+C/X/V` and native `Ctrl+Z/Y` that does not touch the drawing undo stack.
- `Esc` dismisses the topmost transient layer in order: tooltip, open popover/menu, crosshair or drawing-tool placement, selection, dialog.
- Every shortcut appears in tooltips, menus or the command palette. Disabled shortcuts do nothing and are not announced.
- `F1` opens Settings > Shortcuts; `F10` focuses the top bar; `Alt` toggles mnemonic underlines; `F6` cycles regions.

### 2.3 Global shortcuts (design target)

| Shortcut | Action | Notes |
|---|---|---|
| `Ctrl+K` | Open command palette | If already open, focuses its input |
| `Ctrl+,` | Open Settings | Returns focus to invoker on close |
| `F1` | Open Settings > Shortcuts | Read-only shortcut reference |
| `Ctrl+Shift+S` | Focus symbol search | Opens search popover; Esc restores previous symbol |
| `Ctrl+Shift+I` | Import data... | Opens Import dialog |
| `Ctrl+Shift+A` | New alert for the active pane symbol | Disabled in replay with tooltip |
| `Ctrl+Shift+R` | Start replay / exit replay | Active once replay is wired |
| `Ctrl+B` | Toggle watchlist | Collapses to 0 width; focus moves to chart when the list hides |
| `Ctrl+Z` / `Ctrl+Y` (`Ctrl+Shift+Z`) | Undo / redo in active context | Drawings when chart focused; workspace layout edits otherwise; text fields use native undo |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy / cut / paste | Native in text fields; on a focused chart with a selected drawing, duplicates/removes/inserts it shifted one bar right (clamped to the replay cursor in replay) |
| `F6` / `Shift+F6` | Next / previous region | Top bar -> Watchlist -> Chart panes -> Tool rail -> Status strip |
| `F10` | Focus top bar | Restores last top-bar focus |
| `Alt` | Show / hide mnemonics | Letter keys activate top-bar/menu items; `Alt+F` opens the app menu |
| `Esc` | Dismiss topmost transient layer | See rule above |
| `Alt+F4` | Close window | Platform shortcut; workspace state is journaled as it changes |

### 2.4 Toolbars, symbol search and menus (design target)

| Context | Keys | Action |
|---|---|---|
| Top bar (toolbar) | `Tab` enters at last focused control; `Left/Right` move between controls; `Enter/Space` or `Down` activates/opens; `Esc` returns to the bar | Roving tab stop: the whole top bar is one Tab stop |
| Symbol search popover | Type to filter; `Up/Down` highlight; `Enter` open in active pane; `Ctrl+Enter` open in a new pane below; `Esc` close and restore | Focus stays in the field while results update |
| Menus (app, layout, pane, context) | `Up/Down`, `Home/End`, `Right` open submenu, `Left` close submenu, `Enter` activate, `Esc` close and return focus to anchor | First item focused on open; `Shift+F10` or the context-menu key opens a context menu |
| Tool rail (toolbar) | `Up/Down` move between tools and toggles; `Enter/Space` activate | Single roving Tab stop |

### 2.5 Watchlist (design target)

| Key | Action |
|---|---|
| `Up/Down` | Move selection one row |
| `Home/End` | First / last row |
| `PageUp/PageDown` | Move one viewport minus one row |
| `Enter` | Open selected symbol in the active pane |
| `Ctrl+Enter` | Open selected symbol in a new pane below the active pane |
| `Insert` | Open add-symbol popover |
| `Delete` | Remove selected symbol (undoable via toast; no confirm dialog) |
| `Shift+F10` / Menu key | Row context menu |

The list is one Tab stop with roving focus; header controls (watchlist selector, add button, overflow menu, sort buttons) are separate Tab stops in visual order before the list.

### 2.6 Chart panes, crosshair and drawing tools (design target)

| Key (chart region focused) | Action |
|---|---|
| `Left/Right` | Pan 10% of visible bars (`Shift`: 50%) |
| `Up/Down` or `+`/`-` | Zoom in / out one step (1.25x) anchored at the keyboard crosshair when active, else at the right edge |
| `Home/End` | Jump to the oldest loaded bar / latest bar |
| `R` | Reset the pane's price scale to auto-fit |
| `C` | Enter/exit keyboard crosshair mode. Inside it: `Left/Right` move 1 bar (`Shift`: 10 bars), `Up/Down` cycle the price line through O, H, L, C of the focused bar |
| `1`-`8` | Set the timeframe for the active pane: 1m, 5m, 15m, 30m, 1h, 4h, 1d, 1w |
| `Enter` | With a drawing selected: open its Properties; with a placement tool and keyboard crosshair active: place the next anchor |
| `Delete` / `Backspace` | Delete the selected drawing (undoable with `Ctrl+Z`) |
| `Esc` | Cancel tool placement, exit keyboard crosshair, then deselect drawing |
| `Tab` / `Shift+Tab` | Move through the chart stack: pane header menu button -> pane chart region -> splitter -> next pane |
| Splitter focused | `Up/Down` resize by 8 DIP (`Shift`: 32 DIP), `Home/End` min/max, `Enter` restore the default split |
| Replay active | `Left/Right` step the cursor 1 bar (`Shift`: 10 bars), `Ctrl+Left/Right` pan 10% (`Ctrl+Shift`: 50%), `Home/End` jump to replay start/end, `Space` play/pause, `Esc` exit replay |
| Text drawing | Typing goes to the in-chart text editor; `Ctrl+Enter` commits, `Esc` cancels, `Enter` inserts a newline |

### 2.7 Command palette (design target)

`Ctrl+K` opens it with focus in the input. `Up/Down` move the selection (wrapping), `PageUp/PageDown` move 8 rows, `Enter` runs the selected row, `Ctrl+Enter` opens the selected symbol in a new pane below, `Esc` closes and restores focus. `Tab` does not leave the input. Typing `>`, `@` or `#` switches to commands-only, symbols-only or settings-only mode; `Backspace` in an empty mode query returns to All mode. While the palette input has focus no other single-key shortcut fires.

### 2.8 Dialogs (design target)

- `Tab` / `Shift+Tab` cycle within the dialog (focus trap). `Enter` triggers the default action from single-line inputs and selects when valid; `Ctrl+Enter` submits from multiline fields; `Esc` cancels (with a "Discard ...?" confirm when the form is dirty).
- `Space` toggles checkboxes and switches; `Up/Down` move within radio groups, selects, tab lists and numeric inputs.
- Settings tab list: `Up/Down` switch tabs immediately; `Tab` moves from the tab list into the panel and on to the footer.
- Import column mapping: `Tab` moves Time -> Open -> High -> Low -> Close -> Volume -> format options; `Enter` triggers `Import` only when enabled.
- Confirmation dialogs put initial focus on the safe action (`Cancel`); destructive buttons repeat the verb and use danger styling.
- Alerts panel: `Up/Down` move through Active and History rows; `Enter` opens or expands delivery attempts; `Space` toggles enable/disable on an Active rule; `Delete` removes a rule after a confirmation naming it; `Esc` closes the panel and returns focus to the Alerts button.

The complete per-control tables (top bar, popovers, drawing rail, pane header, replay bar, status strip, settings, import, alert dialog, about) are in [docs/design/accessibility.md section 2](design/accessibility.md#2-keyboard-map) and [wireframes.md](design/wireframes.md).

## 3. Focus

- **Focus ring:** dual ring drawn just outside the widget bounds — 2 px `color.focus.inner` + 2 px `color.focus.ring`; contrast is at least 3:1 against every surface (measured values in the design spec, e.g. `focus.ring` on `bg.panel` 7.98 dark / 4.94 light, on `bg.selected` 5.36 / 4.04). Every focusable widget shows it; there is no "outline: none" equivalent. Containers reserve a 4 DIP gutter so the ring is never clipped.
- **Shell Tab order:** the shell follows widget build order: top bar -> left drawing toolbar -> chart column (pane headers, plus the replay bar controls while replay is active) -> right watchlist when shown -> status strip -> open modal (focus is trapped inside the modal and restored on close); see [docs/shortcuts.md](shortcuts.md#tab-order-and-visible-focus). `Tab` never lands on non-interactive text, drag regions, scrims or decorative icons.
- **Roving tab stops:** tab lists, radio groups, menus, command palette results and virtual lists use roving focus; toolbar controls and the drawing toolbar are each their own Tab stop (see Known gaps below).
- **Dialogs and overlays:** initial focus, focus trap and restore-on-close are specified per surface (Settings -> selected tab; Import -> `Change...` file button; Alert -> price field; About -> `Close`; Confirm -> `Cancel`; Command palette -> search input; menus/popovers -> anchor or first item). If the invoker no longer exists, focus goes to the nearest logical ancestor. Changing the symbol moves focus to the active pane's chart region.
- **Focus stability:** data updates, toasts, tick flashes and triggered-alert banners never steal focus. Background job results use toasts/live regions. Focus ring and selection are independent visuals and can appear together.

## 4. UI Automation (UIA) semantics

**Design.** `ochart-ui` builds a semantics tree alongside the widget tree: each node carries `role`, `name`, `description`/`value`, state flags, actions, `bounds` (physical pixels, client coordinates) and children. `ochart-platform-windows` projects that tree to a Windows UIA provider (the toolkit itself stays OS-free). Bounds are recomputed on layout, scroll, splitter drag and DPI change; fully clipped items report an empty rect. The full widget-to-pattern table (ToolBar, StatusBar, Button, Toggle, CheckBox, RadioButton, Tab, Edit, ComboBox, Menu, List/ListItem, Pane, Thumb with RangeValue, Window, ToolTip, ProgressBar, live regions) is in [docs/design/accessibility.md section 5](design/accessibility.md#5-ui-automation-uia-semantics).

**Live regions (design target - not yet wired; the bridge currently raises focus-changed and structure-invalidated events only):** feed-state changes, active pane/symbol/timeframe changes, keyboard crosshair movement (coalesced), drawing placed/deleted/locked, alert created/triggered/missed-while-closed, webhook failures after the retry budget, import completion/failure, command palette result count and replay steps are announced with polite or assertive politeness as specified; toasts never carry the only copy of critical errors.

**Status (honest):**

- **Semantics tree - merged in `ochart-ui` (#42).** `ochart-ui` builds a semantics tree next to the laid-out widget tree: `SemanticsNode { id, role, name, value, description, state, actions, bounds, children }` with roles `Group, Window, Dialog, Button, CheckBox, RadioButton, TabList, Tab, TextInput, ComboBox, List, ListItem, ToolTip, Text, Heading, Slider, ProgressBar, ToolBar, StatusBar, Splitter, Menu, MenuItem, Pane`, the state flags and actions listed in the design spec, physical-pixel bounds, inert base layers behind modals, topmost-dialog exposure and visible-row-only virtual lists. Headless tests exercise it in `ochart-ui` (see [docs/ui-toolkit.md](ui-toolkit.md) sections 3.9 and 4). Note the role/pattern names differ slightly from the M0 design table (for example `TextInput`/`Splitter` in the toolkit vs `Edit`/`Thumb` in the Windows UIA mapping); the bridge is responsible for that mapping.
- **App shell builds on the semantics tree (#44 + Phase B #49/#50).** The app shell (`apps/ochart/src/ui_shell/`) emits the toolkit semantic tree for the shell, replay bar, pane headers, status strip and all dialogs (Settings, Import, About, recovery details, Alerts with tabs and rule rows, alert editor, replay start, Studies, Diagnostics, Export, command palette). Chart plot areas are **not** UI widgets; panes are exposed through their semantic pane nodes/headers, and keyboard chart crosshair navigation remains a follow-up.
- **Windows UIA provider bridge - merged in the platform crates (#47, PR #48).** `ochart-platform::uia` defines the OS-free `UiaTree`/`UiaNode` contract and `ochart-platform-windows::UiaBridge` projects it to Windows UI Automation (server-side providers for `IRawElementProviderSimple`/`Fragment`/`FragmentRoot` with the Invoke, Toggle, SelectionItem and Value patterns, plus best-effort focus-changed and structure-invalidated events). The bridge is verified by unit tests and an external PowerShell `UIAutomationClient` check against `examples/uia_demo.rs` (23 checks pass); contract, mapping and limitations are in [docs/uia.md](uia.md).
- **App wiring - implemented in `apps/ochart` (#23 part 2b, #48/#50).** `uia_app.rs` flattens each rendered frame's semantics into a validated `UiaTree` (role, name, value, description, physical bounds, enabled/focusable/focused/selected/tri-state checked, Invoke/Toggle/Select/SetValue actions); `App::take_uia_update` returns the tree only when it changed; `gfx_loop.rs` attaches `UiaBridge` to the app window (dropped before the window), pushes changed trees and polls actions before each frame; `App::dispatch_uia_request` maps Invoke/Toggle/Select/SetValue/Focus to the same handlers as pointer/keyboard input (tabs switch, watchlist rows select the pane symbol, switches flip, text inputs update drafts, Focus cycles the toolkit focus order to the target). Details: [docs/uia.md](uia.md) section 5.1. Headless tests in `apps/ochart/tests/uia_flows.rs` cover projection, dispatch and rejection of stale/disabled requests.
- **Verification pending for the app surface:** the bridge-level external UIA check is recorded in [docs/uia.md](uia.md); **no** UIA Inspect / Accessibility Insights / Narrator check has been run against the running app yet. The manual app-level check described in [docs/uia.md](uia.md) section 5.1 remains open and must be recorded before a public beta/v1.0; the UIA table will be trimmed to what is actually exposed.

**Known gaps from the merged UI toolkit (`docs/ui-toolkit.md` section 5; still open unless noted):**

- Toolbar controls are each their own Tab stop; single-stop roving focus within toolbars is not implemented (radio groups, tabs, menus, palette results and virtual lists already use roving focus).
- Modal close button is drawn and click-handled but is not a Tab stop; keyboard users close with `Esc`.
- Command palette lists registered commands only; the `>`/`@`/`#` prefix modes and symbols/settings sections from the M0 design remain unimplemented.
- Context menus open via `Ui::open_context_menu` (right-click is not auto-wired); submenus, `Alt` mnemonics, checkable toolbar toggles and IME candidate-window placement are not implemented.
- System high-contrast colour mapping, window chrome/caption hit zones, drag and drop, custom colour/style pickers and animated overlay transitions are not in `ochart-ui` (app or later work).
- Fonts use the system fallbacks `Segoe UI` and `Consolas`; tabular figures are not yet enabled.

## 5. Never color alone

Every color cue has a non-color companion (grayscale screenshots of these states must remain unambiguous):

| Information | Non-color cue |
|---|---|
| Candle direction | Up candles hollow with up wick, down candles solid, doji a horizontal tick; readouts add sign and arrow (`+0.18% ^`, `-0.42% v`, `0.00% =`); blue/orange color-blind mode keeps the same shapes |
| Watchlist / legend change | Explicit sign, arrow glyph, bold symbol on the selected row; sort shown with arrow |
| Feed state (live, reconnecting, stale, delayed, offline, replay) | Unique 16 DIP glyph + fixed uppercase label + tooltip detail; never shown as live when stale/offline |
| Selection / active tool | Selection bar or underline + UIA selected state; 2 px accent bar on the drawing-toolbar edge for the active tool |
| Focus | Dual 4 DIP ring outside the widget bounds, distinct from selection |
| Validation error | Danger icon + message text next to the field + 2 px border, linked via HelpText and live region |
| Alerts | Axis bell tag and badge text (`ARMED`, `TRIGGERED 14:32`, `MISSED WHILE CLOSED`); delivery attempts show outcome as text (`DELIVERED 200`, `RETRY 1/3 503`, `FAILED`); secrets redacted |
| Replay active | `REPLAY` chip in every pane header, replay bar position text, status-strip segment, disabled controls with tooltips |
| Drawing selected | 8x8 resize handles at anchors/midpoints + selection outline |
| Import result / webhook test | Glyph + summary text and counts, skipped rows listed with line and reason |

## 6. Reduced motion

- Setting `appearance.reduced_motion` = `system` (default, follows Windows "Show animations in Windows" / `UISettings.AnimationsEnabled`) | `always` | `never`; changes apply live on `WM_SETTINGCHANGE`.
- When reduced motion is active: every motion token duration is 0 ms, eases become cuts, no fade/translate/scale/slide, spinners stop rotating and show a static busy glyph plus text ("Working..."), tooltips appear after the 400 ms dwell without fade, toasts appear/disappear without slide, list scrolling and keyboard navigation stay instant, the optional watchlist tick tint flash is disabled, and menus, the palette and dialogs open instantly.
- **Implemented (#42 toolkit, #44 app, carried into the merged app):** `Ui::set_reduced_motion(true)` makes the 8-dot spinner static while keeping the `ProgressBar` + `BUSY` semantics; the Settings dialog exposes a **Reduce motion** toggle persisted in `app-prefs.conf` and applied to the toolkit. Overlay entry/exit transitions and tooltip/toast fades are not implemented in `ochart-ui` at all (so there is no motion to disable there, see `docs/ui-toolkit.md` section 5); study/replay/alert state changes render as static chips/text/toasts. **Still open:** automatically following the Windows "Show animations in Windows" / `UISettings.AnimationsEnabled` setting (the in-app toggle is currently manual), live-region announcements, and the optional watchlist tick tint flash. Manual verification in the running app is pending.
- Functional feedback stays: focus rings, selection bars, progress-bar lengths, value changes and live-region announcements are unchanged. No element flashes more than 3 times per second.
- Charts never animate data, pans, zooms, crosshair moves or replay steps regardless of the motion setting.

## 7. High contrast, DPI and text scaling

- **High contrast (current state and target):** built-in HC Dark and HC Light palettes exist in `ochart-ui` with WCAG contrast unit tests, and the Phase A Settings dialog offers **Dark / Light / High contrast** (HC Dark) with `Ctrl+Shift+T` toggling dark/light (from high contrast it returns to dark); the HC choice is persisted in the app-preferences sidecar and the shell high-contrast golden is committed (`apps/ochart/tests/goldens/shell_high_contrast.png`). HC Light is not yet selectable in the app Settings, and automatic switching on the Windows contrast theme ("Use Windows high contrast theme when active") and system contrast-theme colour mapping are **not implemented** (still follow-ups). The HC rules from the design spec (no gradients/shadows/blur, 2 px raised-surface outlines, 2 px minimum chart strokes, minor grid disabled, panel-fill feed chips with focus indicator as the outer 2 px `focus.ring`, HC text >= 7:1 / non-text >= 3:1) are implemented in the toolkit themes/chart painting and remain to be verified against the running app with Accessibility Insights.
- **DPI:** per-monitor DPI v2 (also declared in the application manifest, `packaging/ochart.manifest`); layout computes in DIPs, converts to physical pixels, snaps 1 px strokes and text baselines, and rasterizes glyphs at physical size (no bitmap scaling).
- **Text scaling:** Windows text scale (100-225%) multiplies font size and line height; control heights grow with content; text wraps or ellipsizes with a tooltip and full UIA name; essential values (prices, OHLC, feed labels, dialog buttons) never truncate. Dialogs clamp to `window - 32` and scroll; minimum window is 1024x640 logical.
- **Themes and contrast test (merged):** `ochart-ui` ships unit tests that compute WCAG 2.x contrast for every pair listed in `docs/design/accessibility.md` in all four palettes (dark, light, HC Dark, HC Light) and fail below the recorded minimums (normal text 4.5:1, HC text 7:1, non-text 3:1), and check that token values match the design tables ([`docs/ui-toolkit.md` section 3.10](ui-toolkit.md#310-themes-and-tokens)). They run inside `cargo test --workspace` / `cargo xtask check`.

## 8. Verification checklist and status

The automated/headless coverage exists on the merged tree (Phase A shell #44, Phase B #49/#50, UIA wiring #48/#50), but the manual accessibility and UX pass against the running app has **not** been run and remains a release blocker. Items marked `[ ]` below are open; nothing here claims a formal accessibility sign-off.

- [x] `ochart-ui` contrast unit tests for dark, light, HC Dark and HC Light exist and run in `cargo xtask check` (merged in #42/`cargo test -p ochart-ui`; re-confirm on the release commit).
- [ ] Keyboard-only walkthrough in the running app. Headless coverage: `apps/ochart/tests/headless_flows.rs` (`keyboard_focus_shortcuts_and_esc_cancels_tool`, `dialogs_command_palette_and_theme_and_settings_persist`, `watchlist_add_remove_select_undo_and_persist`, `import_dialog_runs_worker_saves_dataset_and_reports_errors`), `studies_flows.rs`, `drawing_flows.rs`, `drawing_delete_flows.rs`, `export_import_flows.rs`, `alerts_flows.rs`, `replay_flows.rs`, `live_feed_flows.rs`, `chart_ui_flows.rs`, `uia_flows.rs` and the command registry in [docs/shortcuts.md](shortcuts.md). Still pending: a manual keyboard-only run of the shell, studies, alerts (editor/History/delivery attempts), replay, column-mapping import/export, workspace import and live venue/symbol pickers. Keyboard chart crosshair navigation is not implemented.
- [ ] UIA inspection (Accessibility Insights / Inspect + Narrator smoke): the provider bridge is verified with an external UIA client ([docs/uia.md](uia.md)) and the app now projects its semantics tree, attaches the bridge in the window loop and dispatches Invoke/Toggle/Select/SetValue/Focus headlessly (`apps/ochart/tests/uia_flows.rs`); the manual Inspect/Narrator pass against the running app window is still to be done.
- [ ] Focus audit in the running app: dual ring visible on every focusable control on all surfaces (headless toolkit tests + Phase A test `keyboard_focus_shortcuts_and_esc_cancels_tool` cover focus drawing/traps; manual visual audit incl. selected rows, toolbars, chart region, splitters and scroll edges pending).
- [ ] Grayscale audit of section 5 states (goldens include signed readouts, hollow/solid candles, shells, `pane_error_state`, drawings, studies legend, `alerts_editor`, `alerts_history`, `notification_center`, `replay_active`, `live_feed_error_state`; manual grayscale review pending).
- [ ] Reduced-motion run in the running app: the Settings toggle and toolkit static spinner exist; manual check for no rotation/fade/slide and intact feedback pending.
- [x] Shell golden snapshots exist: `apps/ochart/tests/goldens/` has **29** CPU renders - `shell_dark`, `shell_light`, `shell_high_contrast`, `command_palette`, `settings_modal`, `import_dialog`, `layout_four_panes`, `pane_error_state`, `drawing_tool_and_selection`, `drawing_fib_measure_handles`, `drawing_context_menu`, `drawing_properties_dialog`, `drawing_favourites_toolbar`, `studies_pane_legend`, `study_settings_modal`, `export_dialog`, `alerts_editor`, `alerts_history`, `notification_center`, `replay_active`, `live_feed_error_state`, `chart_settings_modal`, `chart_settings_status_line`, `chart_settings_scales_lines`, `chart_settings_canvas`, `chart_settings_picker`, `custom_chart_style`, `layout_1024x640`, `symbol_search_popup` (plus the `ochart-ui` toolkit goldens), all re-blessed and inspected for the #56/#58 drawing-menu, layout, countdown, status-line, chart-settings, symbol-search (#70 refreshed the Chart settings dialog golden and added the tab + colour picker goldens) and #68 drawing-toolbar/properties surfaces. Still to record: text scale 150% and 200% reflow snapshots and DPI 1.0 / 1.25 / 1.5 / 2.0 snapshots of the full app.
- [ ] Windows high-contrast system theme mapping and HC Light in the app Settings verified with Accessibility Insights (not implemented / not yet verified).
- [ ] Error copy review, empty states and first-run experience reviewed (the app has pane loading/error/empty states, watchlist empty state, recovery banner/details, About and alerts/studies/replay states; the formal manual review is still pending).
- [x] Headless focus tests: toolkit tests, `keyboard_focus_shortcuts_and_esc_cancels_tool`, `uia_flows.rs` (Focus requests on shell and modal widgets, dialog focus trap), replay keys (`replay_flows.rs`) and the alert editor/history/notification dialogs (`alerts_flows.rs`) are merged and run in `cargo xtask check`. Keyboard chart crosshair navigation/tests remain unimplemented.

The full M0 design specification remains the source of truth for token values, contrast measurements, per-widget UIA tables and live-region wording: [docs/design/accessibility.md](design/accessibility.md), [docs/design/tokens.md](design/tokens.md), [docs/design/wireframes.md](design/wireframes.md). The implemented toolkit surface and its M3 deviations are documented in [docs/ui-toolkit.md](ui-toolkit.md); the implemented shortcuts are in [docs/shortcuts.md](shortcuts.md) and the feature guide (including current limitations) is [docs/user-guide.md](user-guide.md).
