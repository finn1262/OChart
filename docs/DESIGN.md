# O-Chart Design System and Workstation Layout

> Status: v0.4 design system (2027-01-02, issue #233), applied to every toolbar, flyout, popover, dialog, panel and status chip. Dark mode only.
> Reference for layout organisation only: TradingView-style grouped rail flyouts and a compact top bar; Fidelity Active Trader Pro-style dense multi-panel workstation. No logos, assets, code or branding are copied; every icon is an original O-Chart inline SVG.
> Code basis: `src/ui/theme.css`, `src/ui/rail-model.ts`, `src/ui/drawing-rail.ts`, `src/ui/toolbar.ts`, `src/ui/popovers.ts`, `src/ui/dialogs.ts`, `src/ui/feature-dialogs.ts`, `src/ui/settings.ts`, `src/ui/countdown.ts`, `src/ui/status-bar.ts`, `src/ui/right-panel.ts`, `src/ui/shell.ts`.
> Prior phase record (P3 panel/grid work, #210/#224) remains valid for data-viz semantics and DOM/Canvas token sharing; the layout, rail and control specifications below supersede earlier geometry tables.

## 1. Design-thinking loop

**Who is the user?** A private, local-first trader on Windows who runs O-Chart at 1280x720 up to 2560x1440 (100-150% display scaling), often with one chart plus a watchlist and sometimes a bottom activity strip. They draw on charts while watching live or imported bars, and they expect desktop-grade density: everything one click away, nothing clipped, nothing scrolling that should fit.

**What hurts (baseline v0.3.1 audit, 2027-01-02)?**
- The left rail rendered 31 flat buttons in one scrolling column; at 1280x720 it measured clientHeight 639 vs scrollHeight 708 and showed a scrollbar (screenshot `docs/evidence/ui/before-1280x720-drawn.png`).
- Related tools were undifferentiated; several icons were semantic placeholders (ellipse = brand mark, triangle = area chart, note = script, info line = clock) and titles did not explain variants.
- No candle countdown existed anywhere in the DOM (pane header or status bar), so the user could not see time left in the forming bar.
- Dialogs used a 440 px card with ad-hoc fields: Alerts/Import-export/Replay rendered a 340 px nested card with clipped Webhook placeholders; the drawing-properties dialog had all actions in one footer row; labels wrapped inconsistently.
- The Objects panel clipped "Trend line" to "Trei" at 268 px because seven action buttons consumed the row.
- Nothing let a user pin favourite tools or remember which tools they use most; "stay in drawing mode" did not exist.
- Bar replay blanked the chart on open; importing CSV into a live pane silently mixed venue ticks into the imported series (#239, #240, #243, #247, #248).

**Options considered**

| Option | Pros | Cons | Verdict |
|---|---|---|---|
| Keep 31 flat rail buttons in two narrow columns | No new interactions | Still dense and 336 px tall; 2 x 30 px columns need a 70 px rail; no grouping or personalisation | Rejected |
| Single "Tools" dialog/palette replacing the rail | Unlimited room | Adds a click to every draw action; unlike every charting workstation | Rejected |
| **Grouped split-button rail (cursor + 4 flyout groups + fixed actions) with up to 4 pinned favourites and most-used-first ordering** | All 24 tools reachable in <= 2 clicks; key tools 1 click; fits 648 px with 4 pins; predictable and testable | Flyout open/close state and most-used ordering must be tested | **Chosen** |
| Status-only countdown | One place | Far from the chart; easy to miss | Rejected |
| **Pane-header countdown chip + matching status-bar chip, fed by one pure helper** | Visible beside the chart and in the bottom strip; single contract | Must ignore closed/tick/imported/replay states | **Chosen** |
| Keep 440 px dialogs and patch field widths | Smallest diff | Still cramped at 150% scaling and with 7 colour rows + chart options | Rejected |
| **560 px sectioned dialogs (Colours / Chart / Drawing & workspace; Style / Label / State / Coordinates / Actions)** | Fits 1280x720 without body scroll; readable labels, no wrapping | Slightly larger backdrop | **Chosen** |

**Decision log (autonomous, within issue #233 scope)**
- **D-233-1:** Dark-only palette; 7 persisted colours (background, panel, up, down, grid, crosshair, text); the other tokens are static roles derived for consistent hierarchy.
- **D-233-2:** Drawing rail is 58 px wide with 30 px split buttons (24 px flyout trigger), 4 flyout groups (Trend lines 8 tools, Shapes & levels 6, Annotations 6, Price zones 3) plus a single Cursor button = all 24 tools. Fixed actions: magnet, lock, hide, undo, redo, properties, delete, stay, favourites.
- **D-233-3:** Maximum 4 pinned favourites (tools or actions). 4 pins keep the rail scroll-free at 648 px (even with the bottom panel open, where a container query compacts rows to 24 px).
- **D-233-4:** Most-used ordering: every tool activation increments `railUsage`; within a group the most-used tool becomes the group's primary button and the first flyout row (ties keep catalogue order, default first).
- **D-233-5:** "Stay in drawing mode" defaults off; persisted in `appearance.json`; wired through optional controller methods `setStayInDrawingMode` / `onToolComplete` (#231 contract, optional-chained until the controller lands).
- **D-233-6:** Candle countdown is shown in every pane header and mirrored in the status bar for the active pane. It is active only for a forming bar on a wall-clock timeframe; closed bars, ticks, range bars, replay mode and imported snapshots show `—`.
- **D-233-7:** Imported bar data is a snapshot: the pane's live subscription is stopped, the pane is marked `IMPORTED`, status feed chip shows `FEED · IMPORTED (snapshot)`, and clicking the chip (or choosing a symbol/interval) reloads history and resumes live.
- **D-233-8:** Reset to defaults restores appearance.json defaults (colours, stay mode, pins, usage) and workspace personalisation (single 1x layout, candles, volume on, right panel open, bottom panel collapsed); watchlists are kept.

**How it is tested**
- Vitest: `tests/ui/countdown.test.ts` (all timeframe units, calendar months, leap year, closed/tick/range null, clamping, label formats), `tests/ui/rail-model.test.ts` (catalogue/groups, pin caps, usage ordering, sanitisation), `tests/ui/rail-flyout.test.ts` (DOM flyout open/close, primary switching, pins, stay toggle), `tests/ui/appearance-personalization.test.ts` (settings validation/round-trip), plus existing drawing/context/icon suites.
- Isolated-userData Playwright E2E: `tests/e2e/ui-redesign.spec.ts` (10 tests: scroll-free geometry at 4 sizes, flyouts/Escape/outside click/most-used, pin persistence + cap + compact rail, 1m/5s/tick countdown in the running app, personalisation + reset + reload, dialog width/overflow audit, Objects panel label fit, 10R interval parsing, CSV import isolation + resume, DPR 1/1.25/1.5 matrix with canvas backing-store ratios).
- Evidence, measurements and screenshot paths: `docs/evidence.md` §5 and `docs/evidence/ui/`.

## 2. Colour tokens

Declared in `src/ui/theme.css` `:root`; 7 are persisted via `appearance.json` and applied to the DOM by `appearanceToCssVars`, while Canvas2D derives the same roles through `chartThemeFromColors` (#224).

| Role | Token | Default | Persisted | Usage |
|---|---|---|---|---|
| Canvas background | `--bg` | `#0b0f14` | yes | Chart plot, shell canvas, dialog body |
| Panel surface 1 | `--panel` | `#111821` | yes | Top bar, rail, panels, status bar, dialog header/footer |
| Panel surface 2 | `--panel-2` | `#17202b` | static | Pane headers, popovers/flyouts, inputs, pinned rail buttons |
| Panel surface 3 | `--panel-3` | `#202b39` | static | Hover fill, toasts, pressed buttons |
| Panel surface 4 | `--panel-4` | `#293747` | static | Active/pressed fill |
| Border subtle | `--border-subtle` | `rgba(38,52,70,.55)` | static | Row dividers, section rules |
| Border | `--border` | `#263446` | static | Control borders, panel dividers |
| Border strong | `--border-strong` | `#364a61` | static | Popover/dialog outlines, hover borders |
| Primary text | `--text` | `#e8eef5` | yes | Values, headings, labels, active labels |
| Secondary text | `--muted` | `#8d9cae` | static | Metadata, hints, inactive icons/tabs |
| Field label text | `--muted-strong` | `#a6b4c5` | static | Dialog field labels |
| Accent | `--accent` | `#f0a948` | static | Focus ring, selected tool, primary button, active countdown |
| Accent strong | `--accent-strong` | `#f7bd68` | static | Primary button hover |
| Accent soft / line | `--accent-soft` / `--accent-line` | `rgba(240,169,72,.16)` / `rgba(...,.55)` | static | Selected backgrounds and outlines |
| Up / bullish | `--up` | `#34d399` | yes | Up candles, positive change, LIVE chip |
| Down / bearish, danger | `--down` / `--danger` | `#fb7185` | yes (up/down) | Down candles, errors, delete/danger actions |
| Warning | `--warning` / `--warning-soft` | `#fbbf24` / `rgba(251,191,36,.1)` | static | IMPORTED chip/badge, quarantine strip, stale feed states |
| Grid | `--grid` | `#1a2431` | yes | Chart gridlines (toggled by `--grid-visible`) |
| Crosshair | `--crosshair` | `#7b8ea5` | yes | Crosshair lines and axis labels |

Indicators use the bounded categorical palette (`#f0a948`, `#60a5fa`, `#c084fc`, `#38bdf8`, `#fbbf24`); state is never conveyed by colour alone (text chips such as `FEED · IMPORTED (snapshot)`, `IMPORTED`, compact `L` / `H` flags with `title`/`aria-label` "Locked"/"Hidden", `CLOSE —`).

## 3. Type scale

Font stacks: UI `'Segoe UI', system-ui, -apple-system, sans-serif` (`--font`), numeric/data `'Cascadia Mono', 'Consolas', monospace` (`--mono`). Line-height 1.2 for dense data, 1.4 for prose; countdowns and status values use `font-variant-numeric: tabular-nums`.

| Token | Size | Weight | Family | Used by |
|---|---|---|---|---|
| `--text-xs` | 11 px | 400-700 | UI / mono | Menu & section titles (600, uppercase, tracking .07em), hints, badges, chips (FEED, IMPORTED, flags), status bar, kbd hints (10 px mono) |
| `--text-sm` | 12 px | 400-600 | UI / mono | Dialog subtitles, bottom tabs, chips, watchlist quotes (mono), pane countdown (mono) |
| `--text-md` | 13 px | 400-600 | UI | Body, buttons, inputs, rail flyout rows, fields, object rows, pane titles (600) |
| `--text-lg` | 14 px | 600 | UI | Dialog titles, search input |
| `--text-xl` | 15 px | 700 | UI | Brand wordmark |

## 4. Spacing grid and control geometry

All spacing uses an **8 px grid** with a 4 px half-step for dense controls: `--space-1..6` = 4, 8, 12, 16, 24, 32 px. Panel padding is 8-12 px; menu/dialog horizontal padding is 16 px; gaps inside groups are 4-8 px.

| Element | Dimension | Notes |
|---|---|---|
| Top bar | 46 px high (`--topbar-h`) | border-bottom 1 px; padding 0 8 px (0 6 px below 1400 px) |
| Drawing rail | 58 px wide (`--rail-w`) | padding 4 px 3 px; gap 2 px; never scrolls at target sizes |
| Rail button / group | 30 px high, 51 px wide | split group: 27 px primary + 24 px flyout trigger |
| Rail compact mode | 24 px rows, gap 1 px | `@container ochart-body (max-height: 559px)`, e.g. bottom panel open at 720p |
| Pinned favourites | 30 px each, max 4 | 163 px section + separator at most |
| Pane header | 30 px high (`--pane-header-h`) | title + IMPORTED chip (when applicable) + countdown chip (58 px min) + maximize |
| Right panel | 268 px wide | 36 px tabs, 34 px header, 34 px watch rows |
| Bottom panel | 180 px default, 100-360 px | 5 px resizer, 34 px header |
| Status bar | 26 px high (`--status-h`) | 12 px gaps, mono 11 px |
| Standard button / input | 30 px high (`--control-h`) | padding 0 10 px (buttons), 0 8 px (inputs), radius 6 px |
| Small icon button | 26 x 26 px | dialogs/panels; object-row actions 26 x 24 px |
| Rail flyout / menu | 256 px / 260-360 px | max-height `min(72vh, 100vh - 64px)`, internal scroll only if needed |
| Dialog | 560 px (wide 720 px) | max-width 92vw, max-height 88vh, body scrolls |
| Focus ring | 2 px accent outline, offset 1 px | rail/trigger use offset -2 px |
| Radius | 4 px chips/kbd, 6 px controls, 8 px popovers/dialogs, pill for feed/IMPORTED chips | |

## 5. Icon system

Own inline SVGs in `src/ui/icons.ts` (24 x 24 viewBox, `stroke="currentColor"`, 1.7 stroke, round caps). Sizes: **22 px** brand, **16 px** default (toolbar buttons, rail buttons, menus, dialog icons), **14 px** pin stars, **12 px** flyout chevrons and chip close. No external icon font, no third-party artwork.

| Area | Icons and purpose |
|---|---|
| Drawing tools (unique, purposeful) | cursor, trendline, ray, horizontalRay, channel (parallel channel), regression, hline, vline, crossline, rectangle, ellipse, triangle, fib, fibExt, pitchfork, text, note, arrow, info (info line flag on a line), measure, brush, priceRange, long, short |
| Rail actions | magnet, lock, eye (hide all), undo, redo, sliders (properties), trash (delete), stay (pencil + loop), star / starFilled (favourites, pin manager), chevronRight (flyout trigger) |
| Top bar | search, clock (interval), candles, volume, indicator, layout, save, watchlist (right panel), sliders (bottom panel), settings, chevronDown (More) |
| Menus / dialogs / search | check, close, plus, trash, refresh, maximize/restore, single/splitV/splitH/grid2x2, tree, script |

## 6. Component states and motion

| State | Contract |
|---|---|
| Default | `--panel-2` fill, 1 px `--border` stroke, `--text` label; transparent icon buttons use `--muted` glyph |
| Hover | `--panel-3` fill; toolbar/menu borders stay quiet; panel/icon glyphs lift to `--text`; rail danger actions turn `--danger` with a 12% danger tint |
| Active / selected / pressed | Toolbar and rail toggles: `--accent-soft` fill, `--accent-line` or `--accent` border, `--accent` glyph/label; aria-pressed / aria-checked mirrors state; flyout trigger open = accent; active menu row = accent-soft |
| Focus-visible | 2 px solid `--accent` outline, offset 1 px (inset on rail buttons); search input uses an accent underline on its row |
| Disabled | opacity 0.38, default cursor, no hover change; undo/redo reflect history availability |
| Danger | `--danger` (down) text/border; used for Delete and delete-icon hover; never the only signal (text + trash icon) |
| Motion | Hover/colour transitions 90 ms (`--motion-fast`), popover/menu/flyout/toast entrance 140 ms (`--motion-base`) with `cubic-bezier(0.2, 0, 0, 1)` (fade + 2 px rise). No layout animation. `prefers-reduced-motion: reduce` collapses all durations to 0.01 ms |

## 7. Toolbar and drawing rail

**Top bar** (all titles preserved for tests/automation):
- Brand (logo + wordmark) | primary group: symbol + venue tag (`Ctrl+K`), interval, chart style, volume toggle, Indicators (`/`) | spacer | secondary group: Layouts, Save (`Ctrl+S`), separator, right-panel toggle (`Alt+1`), bottom-panel toggle (`Alt+2`), separator, Settings, More.
- The symbol button and layout name truncate with ellipsis; below 1400 px paddings tighten, below 1100 px the chart-style and Indicators labels collapse to icons while the visible "O-Chart" wordmark always stays. No `overflow: auto`; verified with 0 px horizontal/vertical overflow at 1280x720 through 2560x1440 (and the 1024 px default CI window keeps the wordmark in `document.body.innerText`).

**Drawing rail** (`aside[aria-label="Drawing tools"]`, exactly one scroll-free column):
1. **Pinned favourites** (top, hidden when empty): up to 4 buttons rendered from `appearance.railFavorites` (tool ids or `action:<id>`), each with title `<label> (pinned)` and `data-pinned-id`. Clicking a pinned action runs it; pinned tools show pressed state when active.
2. **Cursor** single button (title `Cursor (Alt+Q)`, `data-tool-id="cursor"`).
3. **Four split-button groups** — primary button (activates the group's current primary tool; `data-tool-id` reflects it and its title is `<label> (shortcut)`) + 24 px flyout trigger (`data-rail-flyout="trend|shapes|annotate|forecast"`, title `More <group> tools`, aria-haspopup=menu, aria-expanded). Flyout panel (`data-rail-flyout-panel`) lists every tool in that group sorted **most-used first** (ties keep default order), with icon, label, shortcut kbd hint and star pin button (`data-pin-id`, aria-pressed, title Pin/Unpin). Selecting a row activates the tool (`data-tool-id`, `data-rail-flyout-item`), records usage and closes the flyout. Keyboard: Enter/Space opens, ArrowUp/Down/Home/End move, Escape closes and returns focus to the trigger; pointerdown outside or selecting a tool closes it. Only one flyout opens at a time.
4. **Separator / fixed actions**: magnet (cycles off -> weak -> strong, title `Magnet: <mode> (Ctrl+Alt+M)`, `data-magnet-mode`), lock all, hide all | separator | undo, redo, properties, delete, **stay in drawing mode** (`data-rail-stay="true"`, aria-pressed), **favourites manager** (`data-rail-flyout="favourites"`). The favourites manager flyout lists all tools grouped + rail actions with star toggles; it explains the 4-pin limit.
- Total at 720p with 4 pins: 648 px content in 648 px available; with the bottom panel open the container query compacts rows so 464 px fits 468 px. No scrollbar in either state (E2E asserts `scrollHeight <= clientHeight`).

**Stay in drawing mode (#231 contract)**: `ChartAppearance.stayInDrawingMode` (default false) is toggled from the rail, the More menu and Settings. Shell applies `controller.setStayInDrawingMode?.(enabled)` on pane creation and appearance changes; on `controller.onToolComplete?.(() => { if (!stayInDrawingMode) { activeTool = null; refreshUI(); } })` the tool clears after a one-shot drawing when stay mode is off. Both controller methods are optional and compile before and after #231 lands.

## 8. Popovers, dialogs and panels

- **Popovers / menus**: `PopoverLayer` keeps single-open, anchored/clamped placement; cards use `--panel-2`, strong border, 8 px radius, shadow, 6 px padding. Menu rows are 30 px high; chips 28 px; menu titles are 11 px uppercase. The interval menu's custom box uses the shared `parseInterval` parser and accepts standard and range timeframes (e.g. `10R`, #247). The More menu adds a Drawing section with the stay-mode checkbox.
- **Settings dialog (560 px)**: sections **Colours** (7 colour inputs, two-column grid, labels "Chart background" ... "Text"), **Chart** (Show chart grid, Auto price scale, Invert price scale, Crosshair mode, Magnet mode, Price scale mode), **Drawing & workspace** (Stay in drawing mode + explanation, pinned tools chips with unpin buttons). Sticky footer: Reset to defaults | spacer | Cancel | Apply settings. Applying preserves unshown fields (timezone, bar spacing, usage counters). Reset restores appearance defaults and workspace personalisation (D-233-8).
- **Drawing properties dialog (560 px)**: subtitle (tool flag + "Data-space drawing"), sections **Style** (Colour, Line width 1-16, Line style solid/dashed/dotted, Opacity 0.1-1), **Label** (Font size 8-72, full-width Label text), **State** (Locked, Hidden checkboxes when store actions exist), **Data-space coordinates** (anchor rows with time/price inputs), **Object actions** (Lock/Unlock, Hide/Show, Bring forward, Send backward, Duplicate), footer Delete (danger, left) | spacer | Cancel | Apply.
- **Feature dialogs (#240)**: Import/export (grouped "Price bars" / "Workspace" action grids), Alerts (two-column field grid + full-width Webhook URL / Webhook secret fields, rule list, redacted delivery log), Bar replay (step controls, speed, status line) render inside `.ochart-dialog > .ochart-feature-panel` filling the 560 px dialog with no nested card, no clipped placeholders and no horizontal overflow.
- **Right panel**: Watchlist (36 px tabs, 34 px rows with mono price/change) and Objects. Object rows are two lines — full-width selectable name with compact `L` / `H` / z-order flags (full "Locked" / "Hidden" text in title + aria-label), then a 24 px action strip (lock, hide, up, down, duplicate, properties, delete), so "Trend line" renders in full at 268 px (#243).
- **Right-panel width is fixed 268 px; bottom panel** tabs "Symbol summary"/"Activity log" use 34 px headers and the 30 px bottom grid.
- **Status bar**: feed chip (LIVE up / DEMO accent / connecting-stale warning / OFFLINE-ERROR danger / **IMPORTED (snapshot)** warning), OHLC (ellipsis if narrow), spacer, countdown chip `CLOSE mm:ss` or `CLOSE —` (accent when running), UTC clock, timezone, platform · version.

## 9. Candle countdown contract

Pure helpers in `src/ui/countdown.ts` (no DOM):
- `barCloseMs(openMs, timeframe)`: exclusive UTC bucket end. Seconds/minutes/hours/days/weeks are fixed durations from the bucket open; months and multi-month buckets end on the first day of the following calendar month (UTC, including leap years); ticks and ranges return `null`.
- `barCountdown(bar, timeframe, nowMs)`: returns `{ endsAt, remainingMs, totalMs, label }` only when `bar.forming === true` and the timeframe has a wall-clock close. Closed bars (forming false or undefined), missing bars, ticks and ranges return `null`. `remainingMs` is clamped to `[0, totalMs]` (clock skew before open shows the full duration; a stale forming bar stops at 00:00, never negative or wrapped). `label` is `MM:SS` under 1 hour, `H:MM:SS` under 1 day, `Dd HH:MM:SS` above, rounding up to whole seconds so 00:00 means closed.
- `countdownDisplay(...)` returns `{ active, label, endsAt }` with the inactive dash `—`.
- Shell integration: every pane header renders `.ochart-pane-countdown` (`data-countdown-active`, title "Time to bar close"); the active pane's value is mirrored in the status bar. The 1 s clock timer recomputes both, and any history load, symbol/interval change, live commit or replay state change refreshes them in the same UI pass. A pane's `barSeriesKey` (symbol + interval) invalidates the countdown immediately during a switch so stale bars from the previous timeframe can never show a wrong value. Replay mode and imported snapshots force `—`.
- Running-app verification: `tests/e2e/ui-redesign.spec.ts` seeds DEMO-BTC 1m, confirms `MM:SS` ticks down 1-4 s over 2.3 s, switches to 5s (resets at each new bar, always <= 5 s), to 1T (immediately `—` / inactive) and back to 1m (active again).

## 10. Personalisation and persistence

`appearance.json` (`ChartAppearance`, validated by `validateAppearance`; legacy files without the new optional fields stay valid):
- Colours: `background`, `panel`, `up`, `down`, `grid`, `crosshair`, `text` (hex #rrggbb).
- Chart behaviour: `showGrid`, `crosshairMode`, `scaleMode`, `autoScale`, `invertScale`, `syncCrosshair`, `magnetStrength`, `magnetMode`, `displayTimezone`, `barSpacing`.
- New in #233: `stayInDrawingMode` (boolean, default false), `railFavorites` (array of pinnable tool ids or `action:<id>`, canonicalised, deduped, capped at 4; cursor and unknown ids dropped), `railUsage` (map of known tool/action/cursor id -> integer count clamped to 9999, zeros/unknown dropped).
- Workspace document (`workspace.json`): layouts, grid kind, pane symbols/timeframes/chart type/volume/studies/drawings, watchlists, panel visibility, bottom-panel height, crosshair sync.
- Reset to defaults restores `DEFAULT_APPEARANCE` (colours, chart behaviour, stay mode false, favourites [], usage {}) and workspace layout/chart style/panel defaults while keeping watchlists.

## 11. Data visualisation semantics

Candles, hollow candles, OHLC bars, Heikin Ashi, lines, area and volume all read one shared up/down role set; volume lane bars match candle direction at reduced opacity; watchlist change values use the same roles; indicator plots use categorical hues distinct from up/down. Shape also encodes meaning: candle body direction, triangle markers for alerts, dashed lines for crosshair/snap guides. Volume bars use the candle's up/down colour at 38% opacity derived by `chartThemeFromColors`, so DOM and Canvas2D stay synchronised after customisation or reset. Imported snapshots compute watchlist change % from the imported series itself (last two imported bars) and stop the venue feed, so live prices never blend into imported data (#248).

## 12. Responsive and DPI verification matrix

Verified in the running app with `--force-device-scale-factor=<1|1.25|1.5>` (Chromium reports devicePixelRatio 1 / 1.25 / 1.5) and content sizes 1280x720, 1366x768, 1920x1080, 2560x1440. Windows rounds physical pixels at non-100% scaling, so 1366 px at 125% measures 1368 CSS px; all assertions allow <= 4 px.

| Size | DPR | Document overflow | Rail client/scroll H | Top bar client/scroll H | Canvas CSS | Canvas backing | Status bar |
|---|---|---|---|---|---|---|---|
| 1280x720 | 1 | none (1280/1280) | 648/648 | 45/45 | 954x618 | 954x648 | inside viewport |
| 1366x768 | 1 | none (1366/1366) | 696/696 | 45/45 | 1040x666 | 1040x696 | inside viewport |
| 1920x1080 | 1 | none (1920/1920) | 1008/1008 | 45/45 | 1594x978 | 1594x1008 | inside viewport |
| 2560x1440 | 1 | none (2560/2560) | 1368/1368 | 45/45 | 2234x1338 | 2234x1368 | inside viewport |
| 1280x720 | 1.25 | none (1280/1280) | 648/648 | 45/45 | 954 wide | 1193 wide (ratio 1.2505) | inside viewport |
| 1366x768 (inner 1368) | 1.25 | none (1368/1368) | 696/696 | 45/45 | 1042 wide | 1303 wide (ratio 1.2505) | inside viewport |
| 1920x1080 | 1.25 | none (1920/1920) | 1008/1008 | 45/45 | 1594 wide | 1993 wide (ratio 1.2503) | inside viewport |
| 2560x1440 | 1.25 | none (2560/2560) | 1368/1368 | 45/45 | 2234 wide | 2793 wide (ratio 1.2502) | inside viewport |
| 1280x720 | 1.5 | none (1280/1280) | 648/648 | 45/45 | 954 wide | 1431 wide (ratio 1.5) | inside viewport |
| 1366x768 | 1.5 | none (1366/1366) | 696/696 | 45/45 | 1040 wide | 1560 wide (ratio 1.5) | inside viewport |
| 1920x1080 | 1.5 | none (1920/1920) | 1008/1008 | 45/45 | 1594 wide | 2391 wide (ratio 1.5) | inside viewport |
| 2560x1440 | 1.5 | none (2560/2560) | 1368/1368 | 45/45 | 2234 wide | 3351 wide (ratio 1.5) | inside viewport |

Panel states at 1280x720 (DPR 1 and 1.25): right panel hidden -> canvas widens (954 -> 1222 px), rail unchanged 648/648; bottom panel open (180 px) -> canvas 954x438, rail compacts to 468/468 with 4 pinned favourites, status bar still ends at y=720 and document has no horizontal overflow; at 1366x768 with bottom panel open the rail is 516/516. Top-bar buttons are individually checked to sit inside the bar at every size. Default Windows scaling on the test machine is 125%, so the 1.25 rows also reflect the native environment; 100% and 150% were forced with the Chromium switch.

## 13. Defects fixed alongside #233

| Issue | Fix | Coverage |
|---|---|---|
| #239 replay blanks chart | `openFeaturePanel('replay')` seeks the scheduler to the last closed bar so full history stays visible, paused, cursor at 100%; stepping back reveals the prefix | `ui-redesign.spec.ts` replay test + updated `parity-integration.spec.ts` replay assertions |
| #240 feature dialogs narrow/clipped | Feature panels fill the 560 px dialog (no nested card), Alerts uses a labelled two-column grid with full-width Webhook URL/secret inputs, replay controls laid out in a row | dialogue audit in `ui-redesign.spec.ts` (body scrollWidth <= clientWidth, controls inside dialog, webhook inputs > 300 px) |
| #243 Objects panel clips drawing names | Object row split into a full-width name line + 24 px action strip below | objects test asserts "Trend line" label scrollWidth <= clientWidth and all 7 actions inside the 268 px panel |
| #247 interval box rejects 10R | `openTimeframeMenu` uses `parseInterval`, updated hint and error text | unit test in `context-menu.test.ts` + E2E 10R switch |
| #248 CSV import mixes live data | Imported bars are a snapshot: live subscription stopped, generation bumped, pending commit cancelled; pane shows IMPORTED chip and `FEED · IMPORTED (snapshot)`; countdown inactive; quotes derived only from imported bars; chip (or symbol/interval selection) reloads history and resumes live | unit + E2E with latency mock emitting klines after import, verifying OHLC/watchlist unchanged, then resume + live update |

## 14. Architecture alignment

No change to the process model in `docs/ARCHITECTURE.md`: Electron main owns networking, validated IPC and atomic storage; the sandboxed renderer owns UI, chart Canvas2D rendering and data/indicator orchestration. New pure UI modules (`rail-model.ts`, `countdown.ts`) have no DOM dependencies and are unit-tested in Node. `ChartAppearance` remains the single appearance contract for DOM tokens (`appearanceToCssVars`) and Canvas2D (`chartThemeFromColors`). Shared wiring changes in `shell.ts` are additive: optional `setStayInDrawingMode`/`onToolComplete` controller calls, countdown refresh inside `refreshStatus`, imported-snapshot state on `PaneRuntime`, optional 4th argument `onResetWorkspace` on `openSettingsDialog`, and optional fields on `RailState`/`RailCallbacks`/`StatusBarState`.
