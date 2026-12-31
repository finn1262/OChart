# Reusable findings for the 2026-12-31 TradingView parity run

## Live TradingView study (2026-12-31, browser: OpenCode Desktop in-app Chromium)
- URL: https://www.tradingview.com/chart/ (AAPL 1D loaded; viewport 467x686 gave a single clean chart with full left tool rail; 1200x800 showed a 2-column layout and the right-side Object tree panel).
- Left tool rail category flyouts are opened by the small `>` arrow at x≈46 on each category button, not by clicking the icon (icon click activates the default tool and, for the first drawing, shows a sign-up upsell).
- Complete category/tool list recorded in docs/parity.md P2-01..P2-20 (captured from live flyouts and https://www.tradingview.com/support/solutions/43000703396-drawing-tools-available-on-tradingview/).
- Official shortcuts: https://www.tradingview.com/support/shortcuts/ and https://www.tradingview.com/charting-library-docs/latest/configuration/Shortcuts.md
- Magnet: https://www.tradingview.com/support/solutions/43000472715-drawing-points-don-t-snap-to-ohlc-values-correctly/ + 43000722509-magnet-mode/ (Weak = near OHLC only, Strong = always nearest OHLC, Ctrl temporarily toggles).
- Axis interactions observed directly: dragging time axis stretches/compresses time scale and reveals -/+/reset controls; double-click time axis resets view; dragging price axis stretches price scale and disables Auto; double-click price axis re-enables Auto; price-axis right-click menu offers Auto/Lock price to bar ratio/Invert/Regular/Percent/Indexed to 100/Logarithmic/Move scale to left/Labels/Lines/More settings.
- Crosshair observed directly: horizontal dashed line follows pointer freely with `+ <price>` tag; vertical dashed line steps bar-by-bar with date tag; header OHLC readout tracks the hovered bar.
- Interval menu observed directly: grouped SECONDS/MINUTES/HOURS/DAYS/TICKS/RANGES exactly as in P3-01..P3-06, plus textbox "Search or add: 5m, 2h, 1D" and "Edit list" with checkboxes and star buttons for favourites. Custom intervals (e.g. 7m) are paywalled on the live site, so custom-entry behaviour is specified from the help/docs rather than live interaction.
- Object tree (right panel): tabs "Object tree" / "Data window", buttons "Create a group of drawings", "Clone, Copy", "Move to", "Manage layout drawings".

## OChart audit (historical snapshot at HEAD `6598ead`, 2026-12-31; superseded by the post-audit implementation section below)

> Present-tense gap descriptions in this section describe the `6598ead` audit only; see **Post-audit implementation (`d52582c`)** at the end of this file for what shipped afterwards.
- Git repo root is `app/`; workspace root docs are local-only and never tracked.
- Stack: 22-package Rust workspace (18 crates + apps/ochart + xtask + 2 SDK examples), edition 2024, `#![forbid(unsafe_code)]` except approved backend crates, D3D11/DirectWrite/Win32 only in backend crates. No new runtime dependencies outside D8 allowlist.
- Interaction: `ochart-engine/src/chart.rs`, `scale.rs`, `layout.rs`, `render.rs`; app routing `apps/ochart/src/app_input.rs`, `app/mod.rs`, `app/chart_build.rs`, `gfx_loop.rs`.
- Gap: no price-axis or time-axis drag/reset/auto-scale controls (`PriceScale::pan_pixels`/`set_log` have no app callers); no keyboard chart navigation (arrows are replay-only); full per-frame display-list rebuild (no damage/static layer caching, though visible-range-only).
- Drawings: `ochart-engine/src/drawing.rs` struct+enum (`DrawingTool`, `Drawing`, `DrawingStyle`, `DataAnchor` UTC ms+price), 13 tools currently (Trendline, Ray, Horizontal/Vertical line, Rectangle, Circle, Path, Brush, Fibonacci, Text, Measure, Long/Short position). App: `app_actions/drawings.rs`, `drawings_ui.rs`, `commands.rs`, `ui_shell/tool_rail.rs`, `drawing_toolbar.rs`. Storage: `ochart-storage/src/workspace.rs` versioned journal+snapshot with venue/symbol bindings.
- Gaps: need ~100 tool catalogue; weak/strong magnet (currently single bool); keep-drawing toggle; Shift+click measure; Ctrl+drag clone vs multi-drag; object tree; full shortcut set; single shared base behaviour.
- Timeframes: `ochart-core/src/timeframe.rs` supports 8 time intervals + Ticks(u32); `ochart-data/src/aggregate.rs` time aggregation; `ochart-data/src/tick.rs` TickBarBuilder; `ochart-adapters/src/descriptor.rs` trade capabilities per venue.
- Gaps: no seconds (1s..45s), no 2m/3m/45m/2h/3h/3M/6M/12M, no ranges (1R..1000R), no favourites, no custom time interval entry, no session-aware alignment.
- Gates: `cargo xtask check|build|test-ui|bench|package|verify` from `app/`; CI required check; protected `main` needs PR + 1 approving review (same-account caveat: independent reviewer agent posts review comments; owner waiver / temporary enforce_admins toggle used historically).

## Post-audit implementation (2026-12-31, `main` @ `d52582c`)
- **#124 / PR #133 (P1):** axis drag/reset/auto-scale, price-scale modes and context menu, keyboard chart navigation, weak/strong magnet sensitivity, bottom time-axis zoom controls (partial), and the cached crosshair-only display-list path (`docs/engine.md`, `docs/shortcuts.md`, `docs/user-guide.md`, `docs/benchmarks.md` section 5.5). CI `check` green (run 52965608769).
- **#126 / PR #132 (P3-A foundation):** full `Timeframe` catalogue, DST-safe `SessionCalendar` hooks, `RangeBarBuilder`, derived-interval capability declarations (`docs/adapters.md` section 11, `docs/data-format.md` section 5). CI `check` green (run 52968966626).
- **Still open:** #125 (P2-A tool catalogue), #127 (P2-B drawing UX), #128 (P3-B dropdown/favourites/custom intervals), #129 (P3-C session/OHLCV accuracy), #130 (running-app parity QA next to TradingView, fresh clone and release). See `docs/parity.md` for the status contract.
