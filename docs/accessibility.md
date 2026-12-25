# OChart Accessibility

> **Status (2026-12-26, `0.1.0-beta.1` development branch):** the accessibility **specification** is complete ([docs/design/accessibility.md](design/accessibility.md), with token values in [docs/design/tokens.md](design/tokens.md) and layouts in [docs/design/wireframes.md](design/wireframes.md)). The **own UI toolkit `ochart-ui` is merged** (issue #22, PR #42: focus routing and dual focus ring, widget/dialog/menu/palette semantics tree, four themes with WCAG contrast unit tests, reduced-motion spinner handling, headless interaction/golden tests - see [docs/ui-toolkit.md](ui-toolkit.md)). The **Windows UIA provider bridge and the native app shell (issue #23) are still in progress and not in the executable on this branch**, so **no accessibility check in this document has yet been verified against a running application**. This file is the app-level summary: target, keyboard map, focus, UIA semantics status, reduced motion, high contrast, known toolkit gaps and the verification checklist that the M8 pass must record. Details and measured contrast values live in the design spec.

## 1. Target and principles

- **Target:** WCAG 2.2 AA for app chrome and core flows, plus the M3/M8 exit criteria: core flows work keyboard-only with visible focus, and Windows UI Automation exposes buttons, text fields, tabs and lists.
- Charts stay a visual medium, but every chart fact used by core flows (symbol, timeframe, OHLC readout, feed state, alert lines, studies) is also available as text and through keyboard navigation.
- **Principles:** keyboard-first (no mouse-only action); focus is always visible; state is never conveyed by color alone; motion is never required for meaning; built-in high-contrast themes are first-class; text survives 225% scaling and 200% DPI without clipping; screen-reader names are concrete.
- **Documented exceptions:** splitter and overlay-scrollbar pointers are thinner than 24 DIP but have full keyboard alternatives (focusable splitters resized with arrow keys; lists support arrows/PageUp/PageDown/Home/End and UIA ScrollPattern). Disabled controls are exempt from contrast and always expose `enabled = false` in UIA. Windows contrast-theme color mapping is best-effort; built-in HC palettes are the tested target.

## 2. Keyboard map

**Rules**

- Global shortcuts use modifiers (`Ctrl`, `Ctrl+Shift`). Single-key shortcuts fire only when focus is in a non-editable region (chart pane, watchlist list) and never while a text/numeric input, select popup or IME composition is active.
- Text fields keep native editing: arrows, `Home/End`, `Shift`+arrows selection, `Ctrl+Left/Right` word jumps, `Ctrl+A`, `Ctrl+C/X/V` and native `Ctrl+Z/Y` that does not touch the drawing undo stack.
- `Esc` dismisses the topmost transient layer in order: tooltip, open popover/menu, crosshair or drawing-tool placement, selection, dialog.
- Every shortcut appears in tooltips, menus or the command palette. Disabled shortcuts do nothing and are not announced.
- `F1` opens Settings > Shortcuts; `F10` focuses the top bar; `Alt` toggles mnemonic underlines; `F6` cycles regions.

### 2.1 Global shortcuts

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

### 2.2 Toolbars, symbol search and menus

| Context | Keys | Action |
|---|---|---|
| Top bar (toolbar) | `Tab` enters at last focused control; `Left/Right` move between controls; `Enter/Space` or `Down` activates/opens; `Esc` returns to the bar | Roving tab stop: the whole top bar is one Tab stop |
| Symbol search popover | Type to filter; `Up/Down` highlight; `Enter` open in active pane; `Ctrl+Enter` open in a new pane below; `Esc` close and restore | Focus stays in the field while results update |
| Menus (app, layout, pane, context) | `Up/Down`, `Home/End`, `Right` open submenu, `Left` close submenu, `Enter` activate, `Esc` close and return focus to anchor | First item focused on open; `Shift+F10` or the context-menu key opens a context menu |
| Tool rail (toolbar) | `Up/Down` move between tools and toggles; `Enter/Space` activate | Single roving Tab stop |

### 2.3 Watchlist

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

### 2.4 Chart panes, crosshair and drawing tools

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

### 2.5 Command palette

`Ctrl+K` opens it with focus in the input. `Up/Down` move the selection (wrapping), `PageUp/PageDown` move 8 rows, `Enter` runs the selected row, `Ctrl+Enter` opens the selected symbol in a new pane below, `Esc` closes and restores focus. `Tab` does not leave the input. Typing `>`, `@` or `#` switches to commands-only, symbols-only or settings-only mode; `Backspace` in an empty mode query returns to All mode. While the palette input has focus no other single-key shortcut fires.

### 2.6 Dialogs

- `Tab` / `Shift+Tab` cycle within the dialog (focus trap). `Enter` triggers the default action from single-line inputs and selects when valid; `Ctrl+Enter` submits from multiline fields; `Esc` cancels (with a "Discard ...?" confirm when the form is dirty).
- `Space` toggles checkboxes and switches; `Up/Down` move within radio groups, selects, tab lists and numeric inputs.
- Settings tab list: `Up/Down` switch tabs immediately; `Tab` moves from the tab list into the panel and on to the footer.
- Import column mapping: `Tab` moves Time -> Open -> High -> Low -> Close -> Volume -> format options; `Enter` triggers `Import` only when enabled.
- Confirmation dialogs put initial focus on the safe action (`Cancel`); destructive buttons repeat the verb and use danger styling.
- Alerts panel: `Up/Down` move through Active and History rows; `Enter` opens or expands delivery attempts; `Space` toggles enable/disable on an Active rule; `Delete` removes a rule after a confirmation naming it; `Esc` closes the panel and returns focus to the Alerts button.

The complete per-control tables (top bar, popovers, drawing rail, pane header, replay bar, status strip, settings, import, alert dialog, about) are in [docs/design/accessibility.md section 2](design/accessibility.md#2-keyboard-map) and [wireframes.md](design/wireframes.md).

## 3. Focus

- **Focus ring:** dual ring drawn just outside the widget bounds — 2 px `color.focus.inner` + 2 px `color.focus.ring`; contrast is at least 3:1 against every surface (measured values in the design spec, e.g. `focus.ring` on `bg.panel` 7.98 dark / 4.94 light, on `bg.selected` 5.36 / 4.04). Every focusable widget shows it; there is no "outline: none" equivalent. Containers reserve a 4 DIP gutter so the ring is never clipped.
- **Shell Tab order:** top bar toolbar (one stop) -> watchlist header controls -> watchlist list (one stop) -> chart stack per pane (pane header menu button -> chart region -> splitter) -> tool rail (one stop) -> status strip interactive segments. `F6`/`Shift+F6` cycle the five regions; Tab never lands on non-interactive text, drag regions, scrims or decorative icons.
- **Roving tab stops:** top bar toolbar, tool rail, watchlist list, tab lists, radio groups, menus and command palette results (focus stays in the input; selection is exposed to UIA).
- **Dialogs and overlays:** initial focus, focus trap and restore-on-close are specified per surface (Settings -> selected tab; Import -> `Change...` file button; Alert -> price field; About -> `Close`; Confirm -> `Cancel`; Command palette -> search input; menus/popovers -> anchor or first item). If the invoker no longer exists, focus goes to the nearest logical ancestor. Changing the symbol moves focus to the active pane's chart region.
- **Focus stability:** data updates, toasts, tick flashes and triggered-alert banners never steal focus. Background job results use toasts/live regions. Focus ring and selection are independent visuals and can appear together.

## 4. UI Automation (UIA) semantics

**Design.** `ochart-ui` builds a semantics tree alongside the widget tree: each node carries `role`, `name`, `description`/`value`, state flags, actions, `bounds` (physical pixels, client coordinates) and children. `ochart-platform-windows` projects that tree to a Windows UIA provider (the toolkit itself stays OS-free). Bounds are recomputed on layout, scroll, splitter drag and DPI change; fully clipped items report an empty rect. The full widget-to-pattern table (ToolBar, StatusBar, Button, Toggle, CheckBox, RadioButton, Tab, Edit, ComboBox, Menu, List/ListItem, Pane, Thumb with RangeValue, Window, ToolTip, ProgressBar, live regions) is in [docs/design/accessibility.md section 5](design/accessibility.md#5-ui-automation-uia-semantics).

**Live regions:** feed-state changes, active pane/symbol/timeframe changes, keyboard crosshair movement (coalesced), drawing placed/deleted/locked, alert created/triggered/missed-while-closed, webhook failures after the retry budget, import completion/failure, command palette result count and replay steps are announced with polite or assertive politeness as specified; toasts never carry the only copy of critical errors.

**Status (honest):**

- **Semantics tree - merged in `ochart-ui` (#42).** `ochart-ui` builds a semantics tree next to the laid-out widget tree: `SemanticsNode { id, role, name, value, description, state, actions, bounds, children }` with roles `Group, Window, Dialog, Button, CheckBox, RadioButton, TabList, Tab, TextInput, ComboBox, List, ListItem, ToolTip, Text, Heading, Slider, ProgressBar, ToolBar, StatusBar, Splitter, Menu, MenuItem, Pane`, the state flags and actions listed in the design spec, physical-pixel bounds, inert base layers behind modals, topmost-dialog exposure and visible-row-only virtual lists. Headless tests exercise it in `ochart-ui` (see [docs/ui-toolkit.md](ui-toolkit.md) sections 3.9 and 4). Note the role/pattern names differ slightly from the M0 design table (for example `TextInput`/`Splitter` in the toolkit vs `Edit`/`Thumb` in the Windows UIA mapping); the bridge is responsible for that mapping.
- **Windows UIA provider bridge - not implemented yet.** `ochart-platform-windows` does not yet project the semantics tree to Windows UI Automation (listed as a follow-up in [docs/platform.md section 8](platform.md#8-deviations-limits-and-follow-ups)). The app shell PR (issue #23) is expected to wire the toolkit and the bridge; the plan's M3 exit criterion requires buttons, text fields, tabs and lists to be exposed through UIA.
- **Verification pending:** no UIA Inspect / Accessibility Insights / Narrator check has been run against a running app. The M8 accessibility pass must record the results here once the app shell is merged; the UIA table will be trimmed to what is actually exposed.

**Known gaps from the merged UI toolkit (`docs/ui-toolkit.md` section 5) to reconcile in the M8 pass:**

- Toolbar controls are each their own Tab stop; single-stop roving focus within toolbars is not implemented (radio groups, tabs, menus, palette results and virtual lists already use roving focus).
- Modal close button is drawn and click-handled but is not a Tab stop; keyboard users close with `Esc`.
- Command palette lists registered commands only; the `>`/`@`/`#` prefix modes and symbols/settings sections belong to the app round.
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
| Selection / active tool | Selection bar or underline + UIA selected state; 2 px accent bar on the rail edge for the active tool |
| Focus | Dual 4 DIP ring outside the widget bounds, distinct from selection |
| Validation error | Danger icon + message text next to the field + 2 px border, linked via HelpText and live region |
| Alerts | Axis bell tag and badge text (`ARMED`, `TRIGGERED 14:32`, `MISSED WHILE CLOSED`); delivery attempts show outcome as text (`DELIVERED 200`, `RETRY 1/3 503`, `FAILED`); secrets redacted |
| Replay active | `REPLAY` chip in every pane header, replay bar position text, status-strip segment, disabled controls with tooltips |
| Drawing selected | 8x8 resize handles at anchors/midpoints + selection outline |
| Import result / webhook test | Glyph + summary text and counts, skipped rows listed with line and reason |

## 6. Reduced motion

- Setting `appearance.reduced_motion` = `system` (default, follows Windows "Show animations in Windows" / `UISettings.AnimationsEnabled`) | `always` | `never`; changes apply live on `WM_SETTINGCHANGE`.
- When reduced motion is active: every motion token duration is 0 ms, eases become cuts, no fade/translate/scale/slide, spinners stop rotating and show a static busy glyph plus text ("Working..."), tooltips appear after the 400 ms dwell without fade, toasts appear/disappear without slide, list scrolling and keyboard navigation stay instant, the optional watchlist tick tint flash is disabled, and menus, the palette and dialogs open instantly.
- **Implemented in the toolkit (#42):** `Ui::set_reduced_motion(true)` makes the 8-dot spinner static while keeping the `ProgressBar` + `BUSY` semantics; overlay entry/exit transitions and tooltip/toast fades are not implemented in `ochart-ui` at all (so there is no motion to disable there, see `docs/ui-toolkit.md` section 5). App-level motion (for example the optional watchlist tick flash and following Windows "Show animations") is confirmed in the M8 pass.
- Functional feedback stays: focus rings, selection bars, progress-bar lengths, value changes and live-region announcements are unchanged. No element flashes more than 3 times per second.
- Charts never animate data, pans, zooms, crosshair moves or replay steps regardless of the motion setting.

## 7. High contrast, DPI and text scaling

- **High contrast:** built-in HC Dark and HC Light themes replace dark/light automatically when "Use Windows high contrast theme when active" is on (default) and the platform reports a contrast theme; applies live without restart. HC rules: no gradients, shadows or blur, no tinted feed chips; 2 px raised-surface outlines; 2 px minimum stroke for chart marks and series; minor grid disabled; feed chips use panel fill + 1 px feed-color border + glyph + label; visible focus indicator is the 2 px outer `focus.ring` (`focus.inner` matches the surface). HC text contrast targets are >= 7:1, non-text >= 3:1 (measured values in the design spec). System contrast-theme color mapping is best-effort and must be verified with Accessibility Insights.
- **DPI:** per-monitor DPI v2 (also declared in the application manifest, `packaging/ochart.manifest`); layout computes in DIPs, converts to physical pixels, snaps 1 px strokes and text baselines, and rasterizes glyphs at physical size (no bitmap scaling).
- **Text scaling:** Windows text scale (100-225%) multiplies font size and line height; control heights grow with content; text wraps or ellipsizes with a tooltip and full UIA name; essential values (prices, OHLC, feed labels, dialog buttons) never truncate. Dialogs clamp to `window - 32` and scroll; minimum window is 1024x640 logical.
- **Themes and contrast test (merged):** `ochart-ui` ships unit tests that compute WCAG 2.x contrast for every pair listed in `docs/design/accessibility.md` in all four palettes (dark, light, HC Dark, HC Light) and fail below the recorded minimums (normal text 4.5:1, HC text 7:1, non-text 3:1), and check that token values match the design tables ([`docs/ui-toolkit.md` section 3.10](ui-toolkit.md#310-themes-and-tokens)). They run inside `cargo test --workspace` / `cargo xtask check`.

## 8. Verification checklist and status

The M8 accessibility and UX pass must run and record every item below against the merged app shell (issue #23). **None of these have been run yet on this branch.**

- [x] `ochart-ui` contrast unit tests for dark, light, HC Dark and HC Light exist and run in `cargo xtask check` (merged in #42; re-confirm on the release commit).
- [ ] Keyboard-only walkthrough: open app, switch symbol (`Ctrl+Shift+S`), change timeframe, add an indicator, add/remove a pane, open/close Settings, Import, Alert and About, run a command palette action, toggle theme, edit settings, undo/redo drawings, create/edit an alert (above/below/either, once/every-crossing, missed-while-closed, webhook local-endpoint opt-in) and browse History and delivery attempts — with no mouse.
- [ ] UIA inspection (Accessibility Insights / Inspect + Narrator smoke): main controls expose role, name, patterns and states; live-region announcements fire once per event. Record the actual UIA surface in section 4.
- [ ] Focus audit: dual ring visible on every focusable control on all surfaces, including selected rows, toolbars, chart region, splitters and scroll edges.
- [ ] Grayscale audit of section 5 states (feed chips, candles, selection, alerts, replay, validation).
- [ ] Reduced-motion run in the running app: no rotation/fade/slide, static busy indicators, no tick flash, all functional feedback intact.
- [ ] HC Dark / HC Light and dark/light shell golden snapshots exist in `ochart-ui` (merged #42); text scale 150% and 200% reflow snapshots and DPI 1.0 / 1.25 / 1.5 / 2.0 snapshots of the full app are still to be recorded.
- [ ] Windows high-contrast system theme mapping verified with Accessibility Insights.
- [ ] Error copy review, empty states and first-run experience reviewed.
- [ ] Headless focus tests: Tab order, roving tab stops, dialog trap/restore, Esc layer order, shortcut suppression while typing.

The full M0 design specification remains the source of truth for token values, contrast measurements, per-widget UIA tables and live-region wording: [docs/design/accessibility.md](design/accessibility.md), [docs/design/tokens.md](design/tokens.md), [docs/design/wireframes.md](design/wireframes.md). The implemented toolkit surface and its M3 deviations are documented in [docs/ui-toolkit.md](ui-toolkit.md).
