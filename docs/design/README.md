# OChart Design Direction (M0 draft)

> **Status:** M0 draft (2026-12-25, issue #7), kept as the design direction reference on the final merged M0-M8 tree (2026-12-26). `ochart-ui` implements the four themes/tokens; the app shell and 22 visual goldens implement the direction with the Phase A/B and #58 deviations recorded in [docs/user-guide.md](../user-guide.md), [docs/shortcuts.md](../shortcuts.md), [docs/accessibility.md](../accessibility.md) and [docs/ui-toolkit.md](../ui-toolkit.md). Where this M0 draft differs from the shipped app (for example the #58 shell arrangement with the left drawing toolbar and right watchlist instead of the draft's left watchlist and right rail, some shortcut bindings, the command-palette prefix modes, keyboard chart crosshair navigation, live regions and system high-contrast mapping), the implemented docs and code win. Text and tables only; no pixel-perfect mockups. Tracked under `app/docs/design/`.

## Files

| File | What it is | Primary consumers |
|---|---|---|
| [tokens.md](tokens.md) | Normative color tokens (Dark, Light, High contrast Dark, High contrast Light, chart up/down, grid, series, feed states), typography scale and system-font stacks, spacing/sizes/radii/strokes/icons, elevation, motion and reduced-motion rules | `ochart-ui::theme` (M3, #22), engine/UI golden snapshots (M2 #17, M3 #23), M8 polish (#27) |
| [wireframes.md](wireframes.md) | ASCII wireframes and behavior notes for the shell: custom top/title bar (symbol search, timeframe, add indicator, layout, replay, alerts, settings), left watchlist with 1,000-row virtualization, right drawing tool rail, chart pane chrome, status strip with the six feed states (live, reconnecting, stale, delayed, offline, replay), command palette, Settings/Import/Alert/About dialogs, shared overlays, replay chrome | `apps/ochart` shell (M3, #23), `ochart-replay` (M7, #25), `ochart-alerts` dialog (M6, #24) |
| [accessibility.md](accessibility.md) | Keyboard map, focus order and focus management, contrast targets with measured token ratios, UIA roles/patterns/live regions, never-color-alone inventory, reduced motion, high contrast and DPI/text-scaling rules, M1/M3/M8 verification checklist | `ochart-ui` widgets and semantics (M3, #22), `ochart-platform-windows` UIA bridge, M8 accessibility pass (#27) |

## Direction at a glance

- **Dark-first workstation.** Calm graphite surfaces (`#0D1117` canvas, `#131920` panels), one teal accent (`#2BB3C7`), dense 28 DIP controls, 40 DIP top bar that doubles as the window title bar with in-client caption buttons (46x40 hit zones). Light theme is a first-class peer, not a filter.
- **Four self-contained themes.** `dark`, `light`, `hc_dark`, `hc_light`. Built-in high-contrast palettes take over automatically when Windows reports a contrast theme (default setting, live update). HC removes gradients, shadows, tinted feed chips and minor grid, and thickens strokes.
- **Charts readable without color.** Up candles are hollow, down candles are solid, doji are ticks; every change readout carries a sign and arrow; a color-blind-safe blue/orange mode reuses the same shape rules. Feed state is always glyph + uppercase label + color.
- **System fonts only.** Segoe UI Variable (fallback Segoe UI) for UI, Cascadia Mono / Consolas for diagnostics, tabular figures for numerics. Nothing bundled, no icon fonts; icons come from our own 16px-grid vector set.
- **Keyboard-first.** Global shortcuts are modifier chords; single-key shortcuts act only in the chart and watchlist; `Ctrl+K` palette, `Ctrl+Shift+S` symbol search, `Ctrl+B` watchlist, `F6` region cycling. Dialogs trap and restore focus. Focus is a dual 2px+2px ring outside the widget bounds.
- **Motion is optional.** Charts never animate data, pan, zoom, crosshair or replay. Only overlays and tiny state indicators animate, and reduced motion (system or explicit) zeroes every duration and replaces spinners with static busy glyphs.
- **No lookahead in replay UI.** Replay chrome (M7) hides every bar, tick, study value and drawing segment to the right of the cursor from both rendering and hit-testing. Playback offers 1x/2x/5x/10x/50x speeds, jump to date, auto-pause at end and an explicit buffering/loading state.
- **Alerts per M6.** Cross above, below or either side of a level on bar close; `Once` or `Every crossing` modes with explicit missed-while-closed handling; optional signed webhooks (http/https only, SSRF-checked with an explicit local-endpoint opt-in, redirects refused, bounded retries on transport/5xx only) and a redacted delivery-attempt history in the alert log.
- **Honest feed states.** Exactly six states come from the data layer; the UI never shows stale, delayed, offline, reconnecting or replay data as live.

## How the docs map to code

- **Tokens -> `ochart_ui::theme::Theme`.** `tokens.md` is the source of truth for values. The `Theme` constants mirror the tables; size tokens live in the same module as DIP constants. When a token changes, update `tokens.md`, the `Theme` constants and any affected golden snapshots in the same PR, and re-run the contrast unit test described in `accessibility.md` section 3.
- **Wireframes -> widgets and layouts.** Sizes and states in `wireframes.md` are the acceptance reference for M3 golden snapshots (shell, watchlist, palette, dialogs, feed states) and for the headless interaction tests. The 1,000-row watchlist virtualization note is the M3 exit-criterion design.
- **Accessibility -> semantics tree + UIA bridge + tests.** `ochart-ui` builds the semantics tree described in `accessibility.md` section 5; `ochart-platform-windows` projects it to Windows UIA. The M3/M8 checklists in section 8 are the verification recipe.

## Out of scope for this M0 draft

- Pixel-perfect mockups, brand/logo design and marketing assets. Documentation screenshots/captures now live under [`docs/images/`](../images) and are referenced from [`README.md`](../../README.md) and [`docs/user-guide.md`](../user-guide.md); these design files remain the M0 text specification.
- Chart geometry, tick placement, scale math and drawing interaction math, which are owned by `ochart-engine` (M2, #17); this draft only fixes chrome, tokens and interaction surfaces around the plot.
- Blur shadows: the M1 display list has no blur primitive, so v1 renders outline-only elevation (see `tokens.md` section 6); blur shadows are post-v1.
- Windows system contrast-theme color mapping is specified as best effort; the built-in HC themes are the tested target until the M8 accessibility pass verifies system-theme behavior.
- The Alerts dialog/panel and delivery log (M6, #24) and replay chrome (M7, #25) are wireframed here at their planned scope because they shape the top bar and pane header; their logic ships in those milestones.

## Related documents

- [Data sources catalogue](../data-sources.md) and [ADR 0004](../adr/0004-keyless-data-sources.md) - provider attribution, terms classes and the local-use notice shown in Settings, the feed popover and About.
- [ADR 0001](../adr/0001-architecture.md) - crate map and ownership boundaries used throughout this folder.
- [Public README](../../README.md) and [CONTRIBUTING](../../CONTRIBUTING.md) - project overview and the issue -> branch -> PR workflow.
