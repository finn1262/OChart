# O-Chart Design System and Workstation Layout

> Status: Phase 3 design specification (2027-01-02), issue #210. Dark mode only.
> Reference: Fidelity Active Trader Pro layout organisation (top bar, dense multi-chart grid, collapsible side and bottom panels). No Fidelity branding, order entry, account, or news features are borrowed.
> Code basis: `src/ui/theme.css`, `src/ui/settings.ts`, `src/ui/toolbar.ts`, `src/ui/shell.ts`, `src/ui/popovers.ts`, `src/ui/dialogs.ts`.

## 1. User tasks and current pain points

| Primary task | Current pain point (baseline, v0.2.0) | Design response |
|---|---|---|
| Identify the active market and trust the data | Default Binance-labeled pane rendered synthetic DEMO prices (#208); feed state chip did not reflect the actual adapter | explicit venue tag on the ticker button, feed-state chip bound to the active adapter, no DEMO data under a venue symbol |
| Scan several markets side by side | Fixed right panel, no bottom panel, 1/2/4 grid only | resizable 1/2/4 grid + collapsible right and bottom panels, persisted in workspace preferences |
| Reach frequent actions quickly | Top bar had 13 buttons competing for width (Favourites '?', Range, Import, Alerts, Replay all visible) | visible core group (symbol, interval, style, volume, indicators) + grouped overflow menu for occasional tools |
| Find a symbol | Smart search popup existed but lacked source/market filters | one ticker popup with query ranking plus venue and market filters, keyboard first |
| Understand warnings and status | Quarantine banner stacked up to 16 long sentences and covered the status bar (#209) | bounded 2-line warning strip with dismiss and count; status bar always visible |
| Personalise the chart | Appearance colours, grid, candle style and layouts persisted, but no reset button in settings and no design token contract | documented roles + Reset to default action + consistent CSS variables across canvas and DOM |
| Read data consistently | Up/down colours on candles/volume (Canvas2D `chart/theme.ts` `THEME`) and watchlist (DOM `appearanceToCssVars`) came from separate constants | target: one semantic role set shared by DOM and Canvas2D; tracked as a Phase 3 follow-up (see §3, §10) |

## 2. Options considered (design thinking)

| Option | Pros | Cons | Verdict |
|---|---|---|---|
| Copy Fidelity's exact 4-column terminal including order/positions/news panes | Matches screenshot literally | Violates scope guardrails (no order entry, account, news), trademark/branding risk, overwhelming for charting | Rejected |
| Compact TradingView-like single chart with full-width left rail | Familiar to charting users | Loses the dense multi-panel workstation organisation the user asked for | Rejected |
| **Own dark workstation: 46px top bar, 42px drawing rail, resizable 1/2/4 chart grid, 268px collapsible right panel, collapsible bottom activity strip, 26px status bar** | Dense, task-focused, no out-of-scope panes, fits 1366x768 through 2560x1440 | More layout state to persist and test | **Chosen** |

Decisions recorded autonomously:
- **D-P3-1:** Dark mode only; no light theme, no branding borrowed from the reference screenshot.
- **D-P3-2:** Bottom panel defaults to collapsed so 1366x768 chart height stays usable; right panel defaults to expanded; both toggles persist in `workspace.preferences`.
- **D-P3-3:** Frequent top-bar actions stay visible; Favourites, Range, Import/Export, Alerts, Replay move into a single grouped "More" menu while remaining reachable by keyboard shortcut and E2E selectors.
- **D-P3-4:** Data visualisation semantics: up = `--up`, down = `--down`, volume matches candle direction at lower opacity, indicator plots use a bounded categorical palette distinct from up/down, accent = interactive focus/selection only.

## 3. Colour roles

| Role | Token | Default | Usage |
|---|---|---|---|
| Canvas background | `--bg` | `#0b0f14` | Chart plot background, app shell canvas |
| Panel surface 1 | `--panel` | `#111821` | Top bar, right panel, status bar, bottom panel |
| Panel surface 2 | `--panel-2` | `#17202b` | Pane headers, popovers, inputs, active surfaces |
| Panel surface 3 | `--panel-3` | `#202b39` | Hover, toasts, badges |
| Border subtle | `--border` | `#263446` | Dividers, grid rows, control borders |
| Border strong | `--border-strong` | `#364a61` | Popover/dialog outlines, focus containers |
| Primary text | `--text` | `#e8eef5` | Values, headings, labels |
| Secondary text | `--muted` | `#8d9cae` | Metadata, hints, inactive tabs |
| Accent | `--accent` | `#f0a948` | Focus, selected tool/tab, interactive emphasis (never price direction) |
| Accent soft | `--accent-soft` | `rgba(240,169,72,.16)` | Selected row/tool background |
| Up / bullish | `--up` | `#34d399` | Up candles, positive change, up volume |
| Down / bearish | `--down` | `#fb7185` | Down candles, negative change, down volume, destructive/error text |
| Grid | `--grid` | `#1a2431` | Chart gridlines (suppressed by `--grid-visible: 0`) |
| Crosshair | `--crosshair` | `#7b8ea5` | Crosshair lines and axis labels |

These 14 roles are declared in `src/ui/theme.css`. `appearanceToCssVars` (`src/ui/settings.ts`) persists and applies **seven** appearance colours (`--bg`, `--panel`, `--up`, `--down`, `--grid`, `--crosshair`, `--text`) to the DOM shell; the remaining surface/border/accent roles are static CSS tokens. **Baseline divergence:** `src/chart/renderer.ts` reads the hardcoded `THEME` in `src/chart/theme.ts`, whose values are not read back from `appearanceToCssVars`, so canvas and DOM appearance are not yet synchronised. Unifying them behind one token contract is a **Phase 3 target**, not an implemented feature. Warning colours (amber `#fbbf24`) are reserved for non-fatal feed states; severity is never conveyed by colour alone (explicit text such as `FEED · STALE` and `role="alert"`).

## 4. Type scale

| Role | Size | Weight | Family | Usage |
|---|---|---|---|---|
| Brand | 15 px | 700 | `--font` | O-Chart wordmark |
| Dialog title | 14 px | 600 | `--font` | Dialog headings |
| Body / control | 13 px | 400 | `--font` | Buttons, inputs, panel rows |
| Pane title | 13 px | 600 | `--font` | Symbol · interval header |
| Small / meta | 11 px | 400 | `--font` / `--mono` | Hints, badges, status bar, axis labels |
| Numeric data | 11–13 px | 400–600 | `--mono` (`Cascadia Mono`, `Consolas`) | OHLC, quotes, prices, times |
| Search input | 14 px | 400 | `--font` | `.ochart-search-input` |
| Menu chips / bottom tabs / bottom grid | 12 px | 400 | `--font` | `.ochart-chip`, `.ochart-bottom-tab`, `.ochart-bottom-grid` |
| Object flags | 10 px | 400 | `--font` | `.ochart-object-flag` |

Font stack: `'Segoe UI', system-ui, -apple-system, sans-serif`; numeric stack: `'Cascadia Mono', 'Consolas', monospace`. Line-height 1.2 for dense data rows, 1.4 for prose.

## 5. Spacing grid and control sizes

4 px base grid: 4, 8, 12, 16, 24 px.

| Element | Dimension |
|---|---|
| Top bar height | 46 px |
| Drawing rail width | 42 px; rail buttons 32 x 30 px |
| Pane header height | 28 px |
| Right panel width | 268 px (collapsible) |
| Bottom panel height | 180 px default, resizable 100–360 px (collapsible) |
| Status bar height | 26 px |
| Plain button / input height | ~27 px computed (5 px vertical padding + 15 px body line + 2 px border, radius 5 px) |
| Toolbar button height | 30 px (`.ochart-tool-btn`, padding 5 x 9 px) |
| Icon-only button | min 26 x 26 px |
| Popover / dialog radius | 8 / 9 px |
| Splitter hit area | 6 px |

Minimum interactive target is 26 px; dense workstation rows remain 30–32 px high. Windows DPI scaling (100/125/150%) uses Chromium devicePixelRatio, and canvas backing stores scale by `devicePixelRatio` to avoid blurry text.

## 6. Icon set and component states

Icons: inline SVG from `src/ui/icon-names.ts` (own 16/22 px glyphs, `stroke="currentColor"`, no third-party icon fonts). Purpose mapping: search/magnifier = symbol search, clock = interval, candles = chart style, volume bars = volume, rising line = indicators, layout grid = layouts, gear = settings, lock/eye = drawing state, trash = delete, chevron = collapse.

| State | Visual contract |
|---|---|
| Default | `--panel-2` background, `--border` outline, `--text` label |
| Hover | `--panel-3` background, `--accent` border (icon buttons: `--text` glyph) |
| Active / selected | `--accent-soft` background, `--accent` text and border |
| Focus-visible | 2 px `--accent` outline, 1 px offset |
| Disabled | 0.38 opacity, default cursor |
| Danger | `--down` text on hover/active |
| Feed states | text chip `FEED · <STATE>` with distinct colour + accessible text; never colour-only |

## 7. Toolbar, smart search, popovers and settings

- **Top bar groups (implemented in #211):** brand | symbol + venue tag, interval, chart style, volume, indicators | flexible spacer | layouts, save, right/bottom panel toggles, settings, More menu (Favourites, Range, Import/Export, Alerts, Replay). Baseline v0.2.0 exposed all 13 actions directly; the grouped More menu reduces visible top-bar buttons to 11.
- **Smart ticker search:** one popup triggered by the ticker button or `Ctrl+K`; input ranks exact/prefix/contains matches and supports keyboard Up/Down/Enter/Escape. **Target:** venue and market filter chips (spot/perp/futures); baseline popup shows venue badges and ranking without filter chips. Startup `refreshCatalog()` was removed to avoid seven REST discovery calls on every launch; full venue discovery now runs lazily once per venue on the first local search miss (explicit `refreshCatalog()` remains available), and results merge with the offline fallback.
- **Popovers:** anchored to their trigger and clamped to the shell viewport (8 px margin); single-open policy (`PopoverLayer.closeAll`); Escape, outside pointerdown and trigger toggle all close predictably. Menus cap at `70vh` with internal scrolling, never spilling off screen.
- **Settings dialog:** tabbed (Appearance, Chart, Timezone) with two-column `.ochart-settings-grid`, explicit labels and persisted `appearance.json`. **Target:** a prominent Reset to default action; baseline has per-field defaults via validation rather than a one-click reset.

## 8. Data visualisation semantics

**Target semantics:** candles, hollow candles, OHLC bars, Heikin Ashi, lines, area and volume all read one shared up/down role set; volume lane bars match candle direction at reduced opacity; watchlist change values use the same roles; indicator plots use categorical hues (`#f0a948`, `#60a5fa`, `#c084fc`, `#38bdf8`, `#fbbf24`) distinct from up/down so overlays remain legible. Shape also encodes meaning: candle body direction, triangle markers for alerts, dashed lines for crosshair/snap guides. **Baseline:** DOM uses `--up`/`--down` from `appearance.json` while Canvas2D uses `chart/theme.ts` `THEME`; both default to `#34d399` / `#fb7185`, but customising appearance currently updates DOM only until the token binding is unified.

## 9. Responsive verification matrix

Required checks (automated screenshots + DOM geometry assertions):

| Resolution | 100% | 125% | 150% |
|---|---|---|---|
| 1366 x 768 | status bar visible, no horizontal overflow, right panel collapsible | same | same, More menu collapses overflow |
| 1920 x 1080 | 2-chart grid + right panel + bottom panel | same | same |
| 2560 x 1440 | 4-chart grid + panels | same | same |

Resize checks: dragging the window through each size and toggling panels must keep canvases non-zero, popovers inside the viewport, and the status bar inside the window.

## 10. Architecture alignment

No change to the process model in `docs/ARCHITECTURE.md`: Electron main owns networking, validated IPC and atomic storage; the sandboxed renderer owns UI, chart Canvas2D rendering and data/indicator orchestration. DOM design tokens live in `src/ui/theme.css` and `src/ui/settings.ts` (`appearanceToCssVars`, `readAppearanceVars`); Canvas2D reads `src/chart/theme.ts` `THEME`. Binding canvas rendering to the CSS/appearance token contract is a documented Phase 3 follow-up, not current behaviour.
