# OChart Accessibility Notes

> **Status:** M0 draft (2026-12-25, issue #7). Binding targets for `ochart-ui` widgets and themes (M3, issue #22), the `ochart-platform-windows` UIA provider bridge, and the M8 accessibility pass (issue #27). Token values referenced here live in [tokens.md](tokens.md); layouts live in [wireframes.md](wireframes.md).
>
> Nothing in this document has been verified against a running app yet: the M0 deliverable is the specification. Section 8 lists the checks that M1/M3/M8 must run and record.

## 1. Target and principles

- **Target:** WCAG 2.2 AA for app chrome and core flows, plus the plan's M3 exit criterion: core flows work keyboard-only with visible focus, and UIA exposes buttons, text fields, tabs and lists. Charts remain a visual medium, but every chart fact used by core flows (symbol, timeframe, OHLC readout, feed state, alert lines, studies) is also available as text and through keyboard navigation.
- **Principles:** keyboard-first with no mouse-only action; focus always visible; state never conveyed by color alone; motion never required for meaning; high contrast is a first-class theme pair, not an override hack; text survives 225% scaling and 200% DPI without clipping; screen-reader names are concrete and localized.
- **Documented exceptions (to be re-checked in M8):**
  - Splitter and overlay-scrollbar pointers are thinner than 24 DIP (WCAG 2.5.8 target size). Both have full keyboard alternatives: splitters are focusable and resized with arrow keys; scrollable lists support arrows, `PageUp/PageDown`, `Home/End`, wheel and UIA `ScrollPattern`; the scrollbar track still accepts clicks on a 10 DIP strip.
  - Disabled controls are exempt from contrast; they always pair the disabled look with `enabled = false` in UIA and are never the only way to learn something.
  - Windows system contrast-theme color mapping is best-effort; the built-in HC palettes are the tested target until M8 verifies system-theme mapping with Windows Accessibility Insights.

## 2. Keyboard map

**Rules.**

- Global shortcuts use modifiers (`Ctrl`, `Ctrl+Shift`). Single-key shortcuts only fire when focus is in a non-editable region (chart pane, watchlist list) and never while a text/numeric input, select popup, or IME composition is active.
- Text fields keep native editing: arrows, `Home/End`, `Shift`+arrows selection, `Ctrl+Left/Right` word jumps, `Ctrl+A`, `Ctrl+C/X/V`, and native `Ctrl+Z/Y` that does not touch the drawing undo stack.
- `Esc` dismisses the topmost transient layer in order: tooltip, then open popover/menu, then crosshair or drawing-tool placement, then selection, then dialog.
- Every shortcut listed here appears in tooltips, menus or the command palette with localized key names. Disabled shortcuts do nothing and are not announced.
- `F1` opens Settings > Shortcuts; `F10` focuses the top bar; `Alt` toggles mnemonic underlines; `F6` cycles regions.

### 2.1 Global shortcuts

| Shortcut | Action | Notes |
|---|---|---|
| `Ctrl+K` | Open command palette | If the palette is already open, focuses its input |
| `Ctrl+,` | Open Settings | Returns focus to invoker on close |
| `F1` | Open Settings > Shortcuts | Read-only shortcut reference |
| `Ctrl+Shift+S` | Focus symbol search | Opens search popover; Esc restores previous symbol |
| `Ctrl+Shift+I` | Import data... | Opens Import dialog |
| `Ctrl+Shift+A` | New alert for the active pane symbol | M6 (#24); disabled in replay with tooltip |
| `Ctrl+Shift+R` | Start replay / exit replay (M0 target) | Not bound in the shipped app; replay is opened from the top-bar Replay button, palette `app.replay`/`replay.exit`, or keys inside the active replay bar ([docs/shortcuts.md](../shortcuts.md)) |
| `Ctrl+B` | Toggle watchlist | Collapses to 0 width; focus moves to chart when list hides |
| `Ctrl+Z` / `Ctrl+Y` (`Ctrl+Shift+Z`) | Undo / redo in active context | Drawings when chart focused; workspace layout edits otherwise; text fields use native undo |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy / cut / paste | Native in text fields; on a focused chart with a selected drawing, duplicates/removes/inserts it shifted one bar right (clamped to the replay cursor in replay) |
| `F6` / `Shift+F6` | Next / previous region | Top bar -> Watchlist -> Chart panes -> Tool rail -> Status strip |
| `F10` | Focus top bar | Restores last top-bar focus |
| `Alt` | Show / hide mnemonics | Then letter keys activate top-bar/menu items; `Alt+F` opens the app menu |
| `Esc` | Dismiss topmost transient layer | See rule above |
| `Alt+F4` | Close window | Platform shortcut; workspace state is journaled as it changes |

### 2.2 Toolbars, symbol search and menus

| Context | Keys | Action |
|---|---|---|
| Top bar (toolbar) | `Tab` enters at last focused control; `Left/Right` move between controls; `Enter/Space` or `Down` activates/opens; `Esc` returns to the bar | Roving tab stop: the whole top bar is one Tab stop |
| Symbol search popover | Type to filter; `Up/Down` highlight; `Enter` open in active pane; `Ctrl+Enter` open in a new pane below; `Esc` close and restore | Focus stays in the field while results update |
| Menus (app, layout, pane, context) | `Up/Down`, `Home/End`, `Right` open submenu, `Left` close submenu, `Enter` activate, `Esc` close and return focus to the anchor | First item is focused on open; `Shift+F10` or the context-menu key opens a context menu at the focused widget |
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
| Printable characters | No type-ahead in v1; use `Insert` or the symbol search |

The list is one Tab stop with roving focus; the header controls (watchlist selector, add button, overflow menu, sort buttons) are separate Tab stops in visual order before the list.

### 2.4 Chart panes, crosshair and drawing tools

| Key (chart region focused) | Action |
|---|---|
| `Left/Right` | Pan 10% of visible bars (`Shift`: 50%) |
| `Up/Down` or `+`/`-` | Zoom in / out one step (1.25x) anchored at the keyboard crosshair when active, else at the right edge |
| `Home/End` | Jump to the oldest loaded bar / latest bar |
| `R` | Reset the pane's price scale to auto-fit (same as double-clicking the price axis) |
| `C` | Enter/exit keyboard crosshair mode. Inside it: `Left/Right` move 1 bar (`Shift`: 10 bars), `Up/Down` cycle the price line through O, H, L, C of the focused bar; the pane readout shows that bar |
| `1`-`8` | Set the timeframe for the active pane: 1m, 5m, 15m, 30m, 1h, 4h, 1d, 1w |
| `Enter` | With a drawing selected: open its Properties; with a placement tool and keyboard crosshair active: place the next anchor (first `Enter` = anchor A, second = anchor B; single-anchor tools place on first `Enter`) |
| `Delete` / `Backspace` | Delete the selected drawing (undoable with `Ctrl+Z`) |
| `Esc` | Cancel tool placement, exit keyboard crosshair, then deselect drawing |
| `Tab` / `Shift+Tab` | Move through the chart stack: pane header menu button -> pane chart region -> splitter -> next pane |
| Splitter focused | `Up/Down` resize by 8 DIP (`Shift`: 32 DIP), `Home/End` min/max, `Enter` restore the default split |
| Replay active (M7) | `Left/Right` step the cursor 1 bar (`Shift`: 10 bars), `Ctrl+Left/Right` pan 10% (`Ctrl+Shift`: 50%), `Home/End` jump to replay start/end, `Space` play/pause, `Esc` exit replay |
| Text drawing | Typing goes to the in-chart text editor; `Ctrl+Enter` commits, `Esc` cancels, `Enter` inserts a newline (the editor is a multiline text field while active) |

### 2.5 Command palette

`Ctrl+K` opens it with focus in the input. `Up/Down` move the selection (wrapping), `PageUp/PageDown` move 8 rows, `Enter` runs the selected row, `Ctrl+Enter` opens the selected symbol in a new pane below, `Esc` closes and restores focus. `Tab` does not leave the input. Typing `>`, `@` or `#` switches to commands-only, symbols-only or settings-only mode; `Backspace` in an empty mode query returns to All mode. While the palette input has focus no other single-key shortcut fires.

### 2.6 Dialogs

- `Tab` / `Shift+Tab` cycle within the dialog (focus trap). `Enter` triggers the default action from single-line inputs and selects when valid; `Ctrl+Enter` submits from multiline fields; `Esc` cancels (with a "Discard ...?" confirm when the form is dirty).
- `Space` toggles checkboxes and switches; `Up/Down` move within radio groups, selects, tab lists and numeric inputs (numeric `Up/Down` steps by the instrument tick size; `Shift` x10).
- Settings tab list: `Up/Down` switch tabs immediately; `Tab` moves from the tab list into the panel and on to the footer.
- Import column mapping: selects are standard comboboxes; `Tab` moves Time -> Open -> High -> Low -> Close -> Volume -> format options; `Enter` triggers `Import` only when enabled.
- Confirmation dialogs put initial focus on the safe action (`Cancel`); destructive buttons repeat the verb and use danger styling.
- Alerts panel: `Up/Down` move through Active and History rows; `Enter` opens the focused row or expands/collapses its delivery attempts; `Space` toggles enable/disable on an Active rule; `Delete` removes the rule after a confirmation naming the rule; `Esc` closes the panel and returns focus to the Alerts button.

## 3. Contrast targets and measured values

**Targets.** Normal text: >= 4.5:1 (primary text is designed for >= 7:1). Large text (>= 24 DIP regular or >= 18.66 DIP bold): >= 3:1. Non-text UI parts (control boundaries, icons carrying meaning, focus ring, chart marks): >= 3:1 against adjacent colors. Focus indicator: 2 DIP perimeter with >= 3:1 contrast between focused and unfocused states. Grid lines, hairlines and shadows are decorative and not relied on for information; they aim for 1.5-1.7:1 (major grid) so they stay visible without competing with data.

Measured with the WCAG 2.x relative-luminance formula on the hex values in [tokens.md](tokens.md), straight alpha ignored for opaque tokens (`#RRGGBB` only). M3 adds a unit test in `ochart-ui` that computes these pairs from the theme constants and fails if any value drops below its minimum; the "min" column records the enforced floor.

| Pair (foreground on background) | Dark | Light | Minimum |
|---|---|---|---|
| `text.primary` on `bg.panel` | 15.14 | 17.72 | 4.5 (target 7) |
| `text.primary` on `bg.selected` | 10.17 | 14.49 | 4.5 |
| `text.secondary` on `bg.panel` | 8.58 | 7.95 | 4.5 |
| `text.secondary` on `bg.selected` | 5.76 | 6.50 | 4.5 |
| `text.muted` on `bg.panel` | 6.97 | 5.63 | 4.5 |
| `text.muted` on `bg.hover` | 5.80 | 5.00 | 4.5 |
| `text.muted` on `bg.selected` | 4.68 | 4.60 | 4.5 |
| `text.muted` on `bg.canvas` | 7.45 | 5.14 | 4.5 |
| `accent.text` on `bg.panel` | 9.75 | 6.07 | 4.5 |
| `accent.text` on `bg.selected` | 6.55 | 4.96 | 4.5 |
| `accent.text` on `accent.subtle` | 7.12 | 5.23 | 4.5 |
| `text.on-accent` on `accent.default` | 6.73 | 4.94 | 4.5 |
| `text.on-accent` on `accent.hover` | 8.13 | 6.43 | 4.5 |
| `text.on-accent` on `accent.active` | 5.35 | 8.08 | 4.5 |
| `text.disabled` on `bg.panel` (exempt) | 3.39 | 2.63 | exempt |
| `border.strong` vs `bg.panel` | 4.00 | 3.65 | 3.0 |
| `border.strong` vs `bg.raised` | 3.63 | 3.65 | 3.0 |
| `border.strong` vs `bg.hover` | 3.33 | 3.24 | 3.0 |
| `focus.ring` vs `bg.panel` | 7.98 | 4.94 | 3.0 |
| `focus.ring` vs `bg.raised` | 7.24 | 4.94 | 3.0 |
| `focus.ring` vs `bg.selected` | 5.36 | 4.04 | 3.0 |
| `focus.ring` vs `chart.background` | 8.54 | 4.94 | 3.0 |
| `focus.inner` vs `bg.panel` | 17.68 | 18.38 | 3.0 |
| `focus.inner` vs `bg.selected` | 11.88 | 15.04 | 3.0 |
| `chart.up` / `chart.down` vs `chart.background` | 8.08 / 5.98 | 5.20 / 5.59 | 3.0 |
| `chart.neutral` vs `chart.background` | 7.74 | 5.53 | 3.0 |
| `chart.up.alt` / `chart.down.alt` vs `chart.background` | 6.64 / 9.28 | 6.15 / 5.09 | 3.0 |
| `chart.up.label` on `chart.up` | 7.20 | 5.20 | 4.5 |
| `chart.down.label` on `chart.down` | 6.05 | 5.59 | 4.5 |
| `chart.alert.label` on `chart.alert` | 9.54 | 5.10 | 4.5 |
| `chart.axis.text` vs `chart.background` | 7.45 | 7.28 | 4.5 |
| `chart.crosshair` vs `chart.background` | 7.07 | 5.14 | 3.0 |
| `chart.crosshair.label.text` on `.label.bg` | 16.20 | 17.72 | 4.5 |
| `chart.grid.major` vs `chart.background` (decorative) | 1.66 | 1.56 | - |
| `chart.grid.minor` vs `chart.background` (decorative) | 1.22 | 1.20 | - |
| `series.1`-`series.8` vs `chart.background` (range) | 7.54-10.72 | 5.03-7.08 | 3.0 |
| `status.danger` / `.warning` / `.success` / `.info` on `bg.panel` | 6.40 / 9.66 / 7.55 / 7.69 | 5.80 / 5.10 / 5.20 / 6.08 | 4.5 |
| Feed foregrounds on `bg.panel` (range) | 6.40-10.90 | 5.78-7.64 | 4.5 |
| Feed foregrounds on `feed.*.subtle` chips (range) | 5.10-7.62 | 4.86-6.30 | 4.5 |

Exception worth knowing: light-theme `status.warning` on `bg.selected` is 4.17. On selected rows, status colors are used for the icon or left bar only; text always uses `color.text.primary`.

`border.strong` is scoped to control surfaces, where it passes 3:1: `bg.panel` 4.00 / 3.65, `bg.raised` 3.63 / 3.65, `bg.hover` 3.33 / 3.24 and `bg.canvas` 4.28 / 3.34 (Dark / Light). It is not used as a control boundary on `bg.active` (2.82 / 2.96) or `bg.selected` (2.68 / 2.99) fills; those states are carried by the fill, the accent bar and the UIA state instead.

**High-contrast themes (built-in).** Targets: text >= 7:1, non-text >= 3:1.

| Pair | HC Dark | HC Light |
|---|---|---|
| `text.primary` / `text.secondary` / `text.muted` / `text.disabled` on surfaces | 21.00 / 18.76 / 14.45 / 8.63 | 21.00 / 17.40 / 10.86 / 7.00 |
| `accent.default` on surfaces; `text.on-accent` on `accent.default` | 14.67; 14.67 (hover 16.11, active 11.82) | 9.87; 9.87 (hover 12.82, active 14.59) |
| `accent.text` on `bg.selected` | 8.56 | 7.56 |
| `focus.ring` on `bg.panel` / `bg.selected` | 13.65 / 7.96 | 7.16 / 5.49 |
| `border.strong` on surfaces | 21.00 | 21.00 |
| `chart.up` / `chart.down` / `chart.neutral` vs chart background | 16.07 / 8.32 / 21.00 | 6.63 / 7.16 / 21.00 |
| `chart.up.label` / `chart.down.label` on their fills | 13.02 / 7.44 | 6.63 / 7.16 |
| `chart.alert.label` on `chart.alert` | 14.67 | 7.41 |
| `chart.grid.major` vs chart background | 6.25 | 5.10 |
| Feed foregrounds on surfaces (range) | 8.65-16.07 | 7.48-10.36 |
| `series.1`-`series.8` vs chart background (range) | 7.57-21.00 | 7.16-10.53 |

In the HC themes `focus.inner` equals the panel surface (black in HC Dark, white in HC Light) by design: it is a 2px separator over black-outlined controls and over the scrim, and the visible focus indicator is the 2px `focus.ring` (13.65 on `bg.panel` / 7.96 on `bg.selected` in HC Dark; 7.16 / 5.49 in HC Light).

## 4. Focus order, focus ring and focus management

**Focus ring.** Dual ring drawn just outside the widget bounds: 2px `color.focus.inner` + 2px `color.focus.ring` (`radius.sm` follows the widget corner radius; rows and tabs use square corners). Pixels sit over the surrounding surface, never over the control fill. Contrast against every surface is in section 3. Every focusable widget shows it; there is no `outline: none` equivalent. Scroll containers and toolbars reserve 4 DIP (`space.xs`) gutter; containers that scroll use 4 DIP scroll padding so the ring is never clipped at an edge. Focus is never obscured by sticky headers or overlays.

**Shell Tab order (default layout).**

1. Top bar toolbar (one stop; Left/Right within).
2. Watchlist header controls: watchlist selector -> add symbol -> overflow menu -> sort buttons (Symbol, Last, Chg%).
3. Watchlist list (one stop; arrows move selection).
4. Chart stack, pane by pane: pane header menu button -> chart region -> splitter (all but the last pane).
5. Tool rail toolbar (one stop; Up/Down within).
6. Status strip interactive segments in visual order: feed state -> degraded counter (when present) -> replay segment (when present) -> timezone -> jobs (when jobs exist) -> recovery warning (when present).

`F6` / `Shift+F6` cycle the five regions: Top bar -> Watchlist -> Chart -> Tool rail -> Status strip. Tab never lands on non-interactive text, the drag region, the scrim, or decorative icons.

**Roving tab stops** (one Tab stop, arrows move inside): top bar toolbar, tool rail, watchlist list, tab lists, radio groups, menus, command palette results (focus stays in the input; the selection is exposed to UIA).

**Dialogs and overlays: initial focus, trap and restore.**

| Surface | Initial focus | Trap | Restore on close |
|---|---|---|---|
| Settings | Selected tab in the tab list | Yes | Invoking control |
| Import | `Change...` file button (first mapping field once a file is loaded) | Yes | Invoking control |
| Alert (create/edit) | Price field (text selected) or Condition select when price is empty | Yes | Invoking control |
| About | `Close` | Yes | App menu button that opened it |
| Confirmation dialog | Safe action (`Cancel`) | Yes | Invoking control |
| Command palette | Search input | Yes (Esc closes) | Previously focused element |
| Menus, popovers, symbol search | Anchor button / first item / search field | No (Esc/Tab/focus loss closes) | Anchor button |
| Tooltips | Never focusable | - | - |

If the invoking control no longer exists when a dialog closes (for example after deleting a pane), focus goes to its nearest logical ancestor: the adjacent pane's chart region, the watchlist list, or the top bar. Changing the symbol through search or a watchlist `Enter` moves focus to the active pane's chart region so pan/zoom/drawing keys work immediately.

**Focus stability.** Data updates, toasts, tick flashes and triggered-alert banners never steal focus. Modal dialogs open only from a user action or when the user must resolve a blocking failure; background job results use toasts/live regions. Focus is restored after in-place edits (rename watchlist, add indicator popover). The focus ring and the selected state are independent visuals and can appear together.

## 5. UI Automation (UIA) semantics

`ochart-ui` builds a semantics tree alongside the widget tree: each node carries `role`, `name`, `description`/`value`, `state` flags, `actions`, `bounds` (physical pixels, client coordinates) and children. `ochart-platform-windows` bridges that tree to the Windows UIA provider (the UI toolkit itself stays OS-free). Bounds are recomputed on layout, scroll, splitter drag and DPI change; fully clipped items report an empty rect.

**State flags:** `disabled`, `focusable`, `focused`, `selected`, `checked`, `mixed`, `expanded`, `pressed`, `readonly`, `required`, `invalid`, `busy`, `modal`, `live_polite`, `live_assertive`.
**Actions:** `invoke`, `toggle`, `select`, `expand`, `collapse`, `set_value`, `increment`, `decrement`, `scroll`, `focus`, `show_context_menu`, `realize`.

| Widget | UIA ControlType | Patterns | Name / value / notes | AutomationId examples |
|---|---|---|---|---|
| Top bar, tool rail | `ToolBar` | - | Group names "Top bar", "Drawing tools"; children carry shortcut in `HelpText` | `topbar`, `rail.tools` |
| Status strip | `StatusBar` | - | Name "Status" | `status` |
| Button (text or icon) | `Button` | `Invoke` | Name = label or icon accessible name ("Settings"); `HelpText` = shortcut/hint | `topbar.settings`, `dialog.import.chooseFile` |
| Toggle button (rail toggles, notify toggles) | `Button` | `Invoke`, `Toggle` | ToggleState checked/off | `rail.hideDrawings`, `rail.lockDrawings` |
| Checkbox / switch | `CheckBox` | `Toggle` | Checked state; Space toggles | `settings.general.confirmRemovePane`, `dialog.alert.webhookAllowLocal` |
| Radio button | `RadioButton` | `SelectionItem` | SelectionGroup for the group | `settings.appearance.theme.light` |
| Tabs / tab list | `Tab` + `TabItem` | `SelectionItem` | Selected tab; Up/Down neighbor switching; Ctrl+Tab is not hijacked | `dialog.settings.tabs` |
| Text / numeric input | `Edit` | `Value`, `Text` | Name = field label; `Value.Value` = current text; ReadOnly when applicable; invalid state + message via `HelpText`/live region (UIA has no IsInvalid property) | `dialog.alert.price`, `dialog.alert.webhookUrl`, `topbar.symbolSearch` |
| Select / combobox | `ComboBox` | `ExpandCollapse`, `Selection`, `Value` | Options are `ListItem` children; selected option name as value | `topbar.timeframe`, `dialog.import.mapping.time` |
| Menu bar / menu / item | `MenuBar`, `Menu`, `MenuItem` | `Invoke`, `ExpandCollapse`, `Toggle` | Checkable items expose ToggleState; submenu via ExpandCollapse | `menu.app`, `menu.app.import` |
| Watchlist | `List` | `Selection`, `Scroll`, `VirtualizedItem` (provider) | Single selection; `ItemStatus` = sort state; rows as `ListItem` | `watchlist.list`, `watchlist.row.BTCUSDT` |
| Watchlist row | `ListItem` | `SelectionItem`, `ScrollItem`, `VirtualizedItem` | Name = symbol; Value = last price; `HelpText` = formatted change ("+0.18 percent") and venue; Tab stop only on the list | as above |
| Chart pane | `Pane` | `Value` (read-only) | Name = "Chart: BTC/USDT 1m, Binance"; Value = current readout ("O 64,118.0 H 64,250.5 L 64,050.0 C 64,231.5 +0.18%"); `HelpText` = keyboard hints; child node for pane header menu button (`Button` + `ExpandCollapse`) | `chart.pane.0`, `chart.pane.0.menu` |
| Splitter | `Thumb` | `RangeValue` | Name "Resize BTC/USDT pane" / "Resize watchlist"; Value = size in DIP; arrow keys change it | `chart.splitter.0`, `watchlist.splitter` |
| Drawing rail tool button | `RadioButton` (inside ToolBar) | `SelectionItem` | RadioButton name = tool name; selected = active tool | `rail.tool.trendLine` |
| Feed state button | `Button` | `Invoke`, `ExpandCollapse` | Name = "Feed status: LIVE. Binance BTC/USDT 1m"; state changes raise live-region events | `status.feedState` |
| Jobs button | `Button` | `Invoke`, `ExpandCollapse` | Name includes active job count | `status.jobs` |
| Dialog | `Window` | `Window`, `Transform` | `IsModal = true`; Name = dialog title; focus trapped; SetFocus on open | `dialog.settings`, `dialog.import`, `dialog.alert`, `dialog.about` |
| Command palette | `Window` + `Edit` + `List` | `Value`, `Selection`, `ExpandCollapse` | Input keeps focus; selected `ListItem` fires SelectionItem events; result count live region | `palette.input`, `palette.results` |
| Tooltip | `ToolTip` | - | Not focusable; no interactive children | `tooltip.*` |
| Progress indicator | `ProgressBar` | `RangeValue` | Determinate = percent; indeterminate = `HelpText` "Busy" plus static busy glyph under reduced motion | `dialog.import.progress` |
| Inline banner / toast | `Group` | - | LiveSetting Polite (errors Assertive); children `Text` + action `Button` | `banner.chart.offline`, `toast.*` |
| Alert history / delivery log | `List` + `ListItem` | `Selection`, `ExpandCollapse` | Event rows: Name = "12 Dec 14:32, BTC/USDT crossed above 64,500.00 at 64,512.00, every crossing"; delivery attempt rows: attempt number, time, host, HTTP status or error, duration and outcome (delivered / retrying / failed) as text; secrets redacted | `panel.alerts.history`, `panel.alerts.history.row.0` |

**Live regions and announcements** (polite = queued, assertive = interrupts):

| Event | Politeness | Text / throttling |
|---|---|---|
| Feed state change (live, reconnecting, stale, delayed, offline, replay) | Polite | "BTC/USDT feed reconnecting. Retry 2 of 6." Once per state change |
| Active pane / symbol / timeframe change | Polite | "Active pane: BTC/USDT, 1 hour, Binance" |
| Keyboard crosshair movement | Polite | Readout for the focused bar ("14:32, open 64,118.0, high 64,250.5, low 64,050.0, close 64,231.5, up 0.18 percent"); coalesced to at most 1 update per second |
| Drawing placed / deleted / locked | Polite | "Trend line added" / "Drawing deleted" |
| Alert created / triggered / missed while closed | Polite / Assertive | "Alert armed: BTC/USDT crosses above 64,500.00, every crossing" / "Alert triggered: BTC/USDT crossed above 64,500.00 at 64,512.00" plus persistent banner; a hit detected at next launch is announced as "Alert triggered while OChart was closed: ..." |
| Webhook delivery | Polite | Only failures after the retry budget are announced ("Webhook delivery failed after 3 attempts: HTTP 503"); individual retries are not announced; every attempt stays in History |
| Import progress / completion / failure | None / Polite / Assertive | Progress is only exposed through ProgressBar RangeValue while the dialog is open; completion "Imported 49,981 bars"; failure assertive with skipped-row summary |
| Command palette result count | Polite | Only while palette open, debounced 150 ms: "6 results" |
| Replay cursor step / play-pause | Polite | "Bar 148 of 320, 12 Dec 14:32 UTC"; stepping throttled to 2 announcements per second, play/pause announced immediately |
| Toasts | Polite | Text announced once; toasts never carry the only copy of critical errors |

## 6. Never color alone

Every piece of information carried by color also has a shape, glyph, text or positional cue. Grayscale screenshots of the states below must remain unambiguous (checked in M8).

| Information | Color cue | Non-color cues |
|---|---|---|
| Candle direction | `chart.up` / `chart.down` / `chart.neutral` | Up candles are hollow with an up wick; down candles are solid; doji draw a horizontal tick. Readouts add sign and arrow (`+0.18% ^`, `-0.42% v`, `0.00% =`); color-blind mode offers blue/orange with the same shape rules |
| Watchlist / legend change | Up / down / neutral | Explicit sign, arrow glyph, bold symbol on the selected row; sort shown with arrow |
| Feed state (6 states) | `feed.*` + chip tint | Unique 16 DIP glyph + fixed uppercase label + tooltip detail (LIVE dot, RECONNECTING chasing arrows, STALE hourglass, DELAYED clock with dots, OFFLINE broken link, REPLAY step-play) |
| Selected row / tab / palette item | `bg.selected` | 2px accent bar (row, palette) or 2px accent underline (tab, active pane header) + 600 weight on row symbol; selected state is also in UIA |
| Focus | `focus.inner` + `focus.ring` | Dual 4 DIP ring outside the widget bounds, distinct from selection; never replaced by a color change |
| Active tool | `bg.active` + accent icon | 2px accent bar on the rail edge + pressed/selected state in UIA |
| Checked toggle / checkbox | Accent fill | Check glyph (`x`/tick) or knob position; UIA ToggleState |
| Validation error | `status.danger` | Danger icon + message text next to the field + 2px border; message linked via `HelpText` and live region |
| Alert armed / triggered / history | `chart.alert` line; warning/danger accents | Bell tag on the price axis, badge text (`ARMED`, `TRIGGERED 14:32`, `MISSED WHILE CLOSED`), persistent banner with text on trigger; delivery attempts show outcome as text (`DELIVERED 200`, `RETRY 1/3 503`, `FAILED`) beside glyphs; secrets redacted |
| Replay active | `feed.replay` | `REPLAY` chip in every pane header, replay bar with position text, status-strip segment, disabled top-bar controls with tooltips |
| Offline / stale chart | `feed.offline` / `stale` | Pane header chip + inline banner ("Offline - showing cached data..."), never restyled as live |
| Drawing selected | `chart.selection` | 8x8 resize handles at anchors/midpoints + selection outline |
| Disabled control | `text.disabled` | Not focusable, no hover response, UIA enabled = false, tooltip explains why when relevant |
| Import result | Success/danger tokens | `[ok]` / danger glyph + summary text and counts; skipped rows always listed with line + reason |
| Webhook test | Success / danger | Inline text result ("Test delivered (200) in 240 ms" or error), never only a dot |

## 7. Reduced motion, high contrast, DPI and text scaling

**Reduced motion.** Setting `appearance.reduced_motion` = `system` (default, follows Windows "Show animations in Windows" / `UISettings.AnimationsEnabled`) | `always` | `never`; changes apply live on `WM_SETTINGCHANGE`. When reduced: every motion token duration is 0 ms, eases become cuts, no fade/translate/scale/slide, spinners stop rotating and show a static busy glyph + text ("Working..."), tooltips appear after the 400 ms dwell without fade, toasts appear/disappear without slide (dwell unchanged), list scrolling and keyboard navigation stay instant in every mode (`motion.instant`; focus rings never animate), the optional watchlist tick tint flash is disabled, and menus, the palette and dialogs open instantly. Functional feedback stays: focus rings, selection bars, progress bar lengths, value changes and live-region announcements are unchanged. No element ever flashes more than 3 times per second, and charts never animate data, pans, zooms, crosshair moves or replay steps regardless of the motion setting.

**High contrast.** Built-in HC Dark and HC Light themes replace dark/light whenever "Use Windows high contrast theme when active" is on (default) and the platform reports a contrast theme; the switch applies live without restart. HC rules: no gradients, shadows or blur and no tinted feed chips; 2px raised-surface outlines; 2px stroke minimum for chart marks and series; minor grid disabled; feed chips use panel fill + 1px feed-color border + glyph + label; focus keeps the same 2px + 2px geometry, but `focus.inner` matches the surface and the visible indicator is the 2px outer `focus.ring`. System contrast-theme color mapping is best-effort and must be verified with Accessibility Insights in M8.

**DPI and text scaling.** Per-monitor DPI v2; layout computes in DIPs, converts to physical pixels, snaps 1px strokes and text baselines to physical pixels and rasterizes glyphs at physical size (no bitmap scaling). Windows text scale (100-225%) multiplies font size and line height; control heights grow via `max(token, line_height + 2 * padding_y)`; bars and rows grow with their content. Text wraps or ellipsizes with a tooltip and full UIA name; essential values (prices, OHLC, feed labels, dialog buttons) never truncate. Dialogs clamp to `window - 32` and scroll their body; minimum window stays 1024x640 logical and the shell reflows per [wireframes.md](wireframes.md#1-shell-layout). Pointer targets stay >= 24 DIP at all scales (except the documented splitter/scrollbar exception).

## 8. Verification checklist (M1, M3, M8)

Planned checks - none have been run at M0 (this change only adds documents):

- [ ] `ochart-ui` unit test: compute WCAG contrast for every pair in section 3 for all four themes and fail below the recorded minimums.
- [ ] Keyboard-only walkthrough (M3 exit, extended in M6): open app, switch symbol (`Ctrl+Shift+S`), change timeframe, add indicator, add/remove pane, open/close Settings, Import, Alert and About, run a command palette action, toggle theme, edit settings, undo/redo drawings, create/edit an alert (above/below/either, once/every-crossing, missed-while-closed, webhook local-endpoint opt-in) and browse History and delivery attempts - with no mouse.
- [ ] UIA inspection (Accessibility Insights / Inspect + Narrator smoke): every control in section 5 exposes its role, name, patterns and states; virtualized watchlist rows realize on demand; live-region announcements fire once per event.
- [ ] Focus audit: dual ring visible on every focusable control on all surfaces, including selected rows, toolbars, chart region, splitters, and at scroll edges.
- [ ] Grayscale audit of section 6 states (feed chips, candles, selection, alerts, replay, validation).
- [ ] Reduced-motion run: no rotation/fade/slide anywhere, static busy indicators, no tick flash; all functional feedback intact.
- [ ] HC Dark / HC Light golden snapshots; text scale 150% and 200% reflow snapshots; DPI 1.0 / 1.25 / 1.5 / 2.0 snapshots.
- [ ] Headless focus tests (M3): Tab order, roving tab stops, dialog trap/restore, Esc layer order, shortcut suppression while typing and during IME composition.
- [ ] M8 formal accessibility pass recorded in the docs listed in plan M8, including Windows contrast-theme verification.
