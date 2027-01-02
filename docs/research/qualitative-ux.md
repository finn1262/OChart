# Qualitative UX research — how charting tools handle the workflows O-Chart is fixing

Issue #237. Researched on **2027-01-02** from public vendor documentation, vendor blogs, third-party guides and user forum posts found via web search. **All sources accessed 2027-01-02.** Nothing was copied: no code, assets, branding or screenshots; product names appear only to describe documented behaviour.

**Evidence quality:** vendor docs/blogs (S1–S31, S36–S42, S44) describe documented product behaviour; third-party guides (S43, S45–S54) are secondary and can lag the product; Reddit threads (S32–S35, S39, S55–S73) are **individual user reports/opinions**, not verified statistics. Where a claim comes from a user post it is labelled "user-reported".

## 1. Summary of design-relevant findings

1. **One-shot is the consensus default; "stay" is an explicit, easy-to-miss opt-in.** TradingView returns a drawing tool to the cursor after one object unless "Stay in drawing mode" / "Keep drawing" is on (S6, S7, S8, S45, S46); the thinkorswim Bookmap chart documents the opposite default (drawings added continuously unless the user disables it) (S36). Users get stuck when a "keep drawing" toggle is on without them realising (S55). → A one-shot default **with a visible, persisted "Stay in drawing mode" toggle** and a rail state that always reflects the active tool is the lowest-surprise design; document/tooltip the toggle.
2. **Magnet snapping to OHLC and temporary Ctrl/Cmd snapping are separate, well-known affordances.** TradingView's magnet snaps drawing points to the nearest open/high/low/close, has weak/strong sensitivity, and holding Ctrl/Cmd temporarily flips it while drawing or editing (S1, S2, S4, S5). Its own support docs warn that a strong magnet makes the cursor appear to "lag/jump" (S3). → Keeping magnet as its own toggle **and** adding hold-Ctrl snap to the hovered candle's OHLC (#231) matches the established mental model; show when Ctrl snap is active so it is not mistaken for a bug.
3. **Delete/Backspace and Esc are expected to act on the visible selection.** TradingView's charting-library shortcut list and third-party shortcut references bind Delete/Backspace/middle-click to removing the selected object, Esc to leaving the active tool, Shift to angle locks and Ctrl+drag to cloning (S10, S49, S50). → If a drawing is selected on the canvas, rail actions (Properties, Delete) and keys must target that selection; baseline v0.3.1 does not do this in all paths (`clicks.md`, comment on #231).
4. **Drawing properties live on the selected object, not on a global default.** Guides describe selecting a drawing to get a quick floating style bar, a gear/right-click Settings dialog for colour, thickness and line style, and reuse of the last style for the next drawing (S47, S48, S54). → Properties must edit the selected drawing; changing defaults for future drawings is a separate action. The baseline "Drawing properties" rail button opens `Object: drawing` when nothing is selected in the shell state, while right-click → Properties… on the line works (`clicks.md`).
5. **Indicator pickers are searchable, categorised and have favourites.** TradingView opens an "Indicators, metrics, and strategies" window with search and source/type tabs, and lets users star indicators, drawing tools and timeframes into a Favourites tab for one-click access (S12, S52, S53). → The category + favourites picker planned in #234 is the expected pattern; the v0.3.1 flat list of 9 built-ins (no categories, no favourites) only scales while the catalogue is tiny.
6. **Multi-chart layouts live in the top toolbar and expose explicit sync controls.** TradingView's layout setup is in the top toolbar; the platform docs describe up to 8 charts per layout, and sync options for symbol, interval, crosshair, time and date range (S13–S18). Drawings belong to a symbol; new charts inherit indicators from the first chart but not chart settings (S14, S15). → A top-bar layout switcher with 1/2/4 grids is familiar. Sync must be explicit per link, and each pane needs its own live feed — O-Chart's single-feed bug is #245.
7. **Watchlists and alerts are expected to be live and manageable without opening each symbol.** TradingView supports alerts on a single symbol or a whole watchlist, price or indicator conditions, and watchlist customisation (S19–S23). O-Chart's bar-close-only price alerts are narrower by design; the watchlist quote gap (only symbols opened on a chart show prices) is tracked as #242.
8. **A bar-close countdown is standard and belongs on the price scale, with clock care.** TradingView has offered a countdown on any time interval since 2020; it is enabled from the price scale context menu and is not available on chart types without fixed time intervals; the charting-library docs recommend `getServerTime` so the countdown is correct (S24–S26). → Countdown is expected next to the price label; derive it from a trusted clock and hide it for non-time intervals.
9. **The usual performance complaints are drawings, indicators over large bar sets, long loads and multi-chart lag — in that order.** User reports describe many drawings slowing charts even when hidden (S59), long load/interface lag (S57, S58, S60), indicator computation over the whole bar set slowing loads (S62), plan bar limits of 5k/10k/20k (user-cited, S61), and platform lag once many tabs/charts are open (S73; Fidelity's ATP with more than 6 charts, S32). → 10k bars with a handful of studies and drawings is the realistic stress tier; our baseline at 10k bars in the app holds ~57–60 fps rAF pacing under `--disable-gpu` and drops frames at 100k (`performance.md`).
10. **Fidelity Active Trader Pro contributes dense multi-panel organisation, not interaction conventions.** ATP documents pre-defined workspaces/layouts (including high-resolution layouts), detachable/collapsible sidebars to reduce clutter, and up to five chart tabs per chart window (S27–S29). Users complain about lag with many charts, startup/crashes and clunky UI rather than about the dense layout concept (S32–S35). → Borrowing the layout discipline (top bar, collapsible right panel, collapsed-by-default bottom strip, 1/2/4 grid) without order entry/accounts is consistent with the evidence; reliability and perceived performance matter more than adding panels.

## 2. Tool-by-tool notes

### 2.1 TradingView

| Topic | Documented / reported behaviour | Sources |
|---|---|---|
| Drawing default | Each tool goes back to the cursor after one drawing unless **Stay in drawing mode** (pencil+padlock icon) or **Keep drawing** is on; double-clicking a tool tile keeps that one tool active; Esc puts the tool down. A user who had stay mode enabled was confused why the tool would not stop. | S6, S7, S8, S45, S46, S55 |
| Magnet / Ctrl snap | Magnet snaps drawing points to nearest OHLC; sensitivity is weak/strong; holding Ctrl/Cmd while drawing temporarily turns magnet on, while editing temporarily turns it off; vendor warns of cursor "jump" with magnet on. | S1, S2, S3, S4, S5 |
| Keyboard | Charting-library shortcut table covers drawings/indicators; third-party lists: Delete/Backspace removes the selected object, Ctrl+drag clones, Ctrl+C/V copy/paste, Shift locks angles/measure tool. | S10, S49, S50 |
| Properties | Select a drawing → quick style bar + gear / right-click → Settings for colour, thickness and line style; last style reused for the next object. | S47, S48, S54 |
| Indicator picker | "Indicators, metrics, and strategies" dialog with search box, built-in vs community sections, Favourites tab, star icons to pin tools/indicators/timeframes; "/" opens indicator search. | S12, S52, S53 |
| Layouts | Layout setup button in top toolbar; 1 chart up to 8 charts (platform docs) and 16 (third-party); 12 new grid layouts announced May 2025; sync symbol, interval, crosshair, time, date range; per-pane sync groups. | S13–S18, S51 |
| Watchlist & alerts | Alerts on symbol or watchlist; price alerts and indicator/technical alerts; watchlist rename/copy/share, watchlist alerts. | S19–S23 |
| Countdown | Countdown to bar close on any time interval (blog 2020); toggle via price-scale context menu; unavailable on Renko/Kagi/Point&Figure etc.; datafeed docs recommend server time. | S24, S25, S26 |
| Bars & performance | User-cited plan bar limits 5k (Basic) / 10k (Pro/Pro+) / 20k (Premium); indicator calculations over the entire bar set slow loading; many drawings slow charts even hidden; periodic lag/load complaints. | S56–S63, S73 |

### 2.2 Fidelity Active Trader Pro

- **Layouts & workspace (S27):** pre-defined layouts designed for different trading styles, including high-resolution layouts, plus user workspaces.
- **Sidebars (S28):** snap to left/right edges, expand/collapse with a click, configurable left/right/both, explicitly positioned as reducing screen clutter.
- **Charts (S29):** tabs along the top of a chart window create up to five views of one symbol, each with its own interval and indicators.
- **Main navigation (S30):** top tabs for Accounts, Trade & Orders, Quotes & Watch List, News & Research, Alerts, Charts.
- **Review (S31, third-party):** 20+ drawing tools, 7 chart types, 100+ indicators/patterns, editable indicators and drawings, grid-line opacity, comparison feature.
- **User complaints (S32–S35, user-reported):** lag with more than six charts open, startup needing reboots, random crashes, jumbled spread legs, slow/freezing on Mac, clunky UI. These are user opinions, not audited statistics; they underline that dense multi-panel layouts only work when the app stays responsive and correct.

O-Chart already borrows the dense dark multi-panel organisation and has no order entry, accounts or news (see `docs/DESIGN.md` and `docs/evidence.md`); that boundary is unchanged.

### 2.3 thinkorswim, Webull and others

- **thinkorswim:** the Bookmap chart documents that drawings are added **continuously by default** and a single drawing requires turning that off (S36) — evidence that the one-shot vs stay convention is a product choice users must be able to see and change. The charts manual describes the Active Tool and Drawing Set Selector (S37). Drawing tools are reachable via Charts → Drawings, right-click → Add a drawing, or the Active Tool icon (S38, S39).
- **Webull Desktop:** drawing tools via a pencil icon; customisable widgets/layouts; 60+ indicators and 20+ drawing tools advertised (S40–S43; S43 is a third-party tour).
- **charting.com widget docs (white-label chart component):** utility tools include cursor picker, magnet mode, snap to 45°, hide/show, sync across charts, lock, **favourites**, **Keep Drawing**, remove-all (S44) — the same primitives we plan (favourites + stay toggle) appear as standard building blocks in another charting stack.

## 3. What users complain about (relevant to our fixes)

| Complaint theme | What users report (paraphrased) | Sources | Relevance to O-Chart |
|---|---|---|---|
| Drawing tools sticking / confusion | A tool keeps placing drawings every click; user asks how to make it one-shot. | S6, S7, S55 | One-shot default + visible persisted stay toggle (#231). |
| Cluttered toolbars | Requests to hide chart header buttons, trading buttons, zoom/scroll/reset buttons "always in the way"; a new mobile UI called "horrendous". | S69–S72 | Flyout toolbar with pinned favourites (#233); our rail already overflows 1280x720 (`ui-scaling.md`). |
| Lag while rendering candles / loading | "Incredible amounts of lag when rendering candlesticks"; long load times; 15–20 s to open an indicator or drawing in one report. | S56–S58, S60 | Keep UI work off hot paths, bounded queues; measure draw-call CPU vs real canvas separately (`performance.md`). |
| Many drawings / many bars slow | Charts with many drawings slow even when hidden; indicator over whole bar set slows loading; bar-count limits per plan. | S59, S61, S62, S63 | 10k bars is the realistic tier; drawings and studies are the cost drivers; our 50-drawing case is only in the CPU harness today. |
| Indicator repainting / drift | Indicators that repaint historical signals, alerts repainting, "fake signals". | S64, S65 | Deterministic incremental = batch results, no lookahead (`AGENTS.md` invariants); tests for incremental parity. |
| Data accuracy | Wrong/missing wicks, mismatched prices vs other platforms, "charts/data is not accurate". | S66–S68 | Price accuracy is the P0 #229; explicit feed states and never showing stale/synthetic data as live. |
| Multi-chart / platform performance | Lag when many charts/tabs are open. | S32, S73 | Multi-pane live feeds (#245) and measured frame pacing per layout. |
| Always-visible chrome crowding the chart | Users ask to hide header/zoom buttons because they take chart space. | S69–S71 | Collapsible panels and countdown placement must not add permanent clutter. |

## 4. O-Chart's planned choices checked against the evidence

| O-Chart planned choice | Evidence | Verdict |
|---|---|---|
| **One-shot drawing by default**, stay toggle for repeated drawing | TradingView defaults to one-shot with a stay/keep toggle (S6–S8, S45, S46); thinkorswim defaults to continuous (S36); users get stuck when the toggle is hidden (S55). | **Aligned.** Make the toggle visible in the rail/menu, persist it, show active tool state, and have Esc cancel draft → exit tool (`#231`). |
| **Ctrl snap to OHLC of hovered candle** alongside magnet modes | TradingView magnet snaps to OHLC and Ctrl/Cmd temporarily flips it (S1–S5); its docs warn about cursor jump with strong magnet (S3). | **Aligned.** Distinct hold-Ctrl snap is the documented idiom; show a snap indicator while held. |
| **Flyout toolbar with pinned favourites** (frequent actions visible, occasional tools in More/flyouts) | Clutter complaints target always-visible buttons users cannot hide (S69–S72); the baseline rail has 31 buttons and overflows at 1280x720/1366x768 and at 125%/150% scaling (`ui-scaling.md`). charting.com exposes favourites + keep drawing as standard utilities (S44); TradingView uses Favourites tabs (S12). | **Aligned, with a trade-off.** Hidden-but-favourite-able tools preserve discoverability only if favourites are one click to pin and a searchable/grouped list exists (#233/#234). Keep top-bar essentials (symbol, interval, chart type, indicators, layouts) visible. |
| **Dark-only** | ATP and TradingView are used in dense dark multi-panel setups (S27–S29; `docs/DESIGN.md`); users dislike abrupt UI changes (S72) but no source here measures demand for a light theme. | **Not contradicted; untested.** Keep the recorded product decision (D-P3-1) and verify contrast/focus/high-contrast and reduced-motion rather than adding a theme switch. |
| **Categorised, searchable indicator picker with favourites** | TradingView picker has search + sections + Favourites (S12, S52, S53); our baseline is a flat 9-item list with no categories/favourites. | **Aligned.** Categories + favourites + search match expectations as the catalogue grows (#234); keep adding a study to ≤ 3 clicks once starred. |
| **Live data by default with explicit feed states** (LIVE, CONNECTING, STALE, DELAYED, OFFLINE, DEMO, ERROR, imported/paused) | Trust complaints centre on inaccurate or repainting data (S64–S68); our own #229 (wrong/missing history) and #248 (imported bars blended with live bars) show how states can mislead. | **Aligned.** Add an explicit imported/paused state so imported data is never labelled LIVE (#248); never display stale/forming data as closed/live. |
| **Candle countdown** | Standard in TradingView on any time interval, enabled at the price scale, hidden on non-time charts (S24–S26). | **Aligned.** Put it next to the price label/status with an on/off preference and clock-drift guard; hide for non-time intervals. |
| **2/4-chart layouts with linked symbols/timeframes** | Layouts in top toolbar; sync symbol/interval/crosshair/time/date range (S13–S18); new charts inherit indicators. | **Aligned.** Needs independent live feeds per pane (#245) and explicit per-pane link controls; drawings per symbol (S14). |
| **Bar-close-only alerts + watchlist** | TradingView alerts cover symbol/watchlist, price and indicator conditions (S19–S23); watchlist quotes expected without opening charts. | **Partially aligned.** Bar-close-only is a documented narrower v1 scope; watchlist quotes (#242) and alert management must feel live. |

## 5. Sources (73 unique URLs, all accessed 2027-01-02)

| ID | Source | Type | URL |
|---|---|---|---|
| S1 | Magnet Mode — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000722509-magnet-mode> |
| S2 | Drawing points don't snap to OHLC values correctly — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000472715-drawing-points-don-t-snap-to-ohlc-values-correctly> |
| S3 | Cursor lags/jumps while drawing — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000472716-cursor-lags-jumps-while-drawing> |
| S4 | Drawing on the chart just got easier! — TradingView Blog (2019) | Vendor blog | <https://www.tradingview.com/blog/en/drawing-on-the-chart-just-got-easier-14315> |
| S5 | TradingView on X: Magnet mode snaps to nearest OHLC | Vendor social | <https://x.com/tradingview/status/1696604730737168872> |
| S6 | My drawing tool keeps placing new drawings every time I click on the chart — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000762939-my-drawing-tool-keeps-placing-new-drawings-every-time-i-click-on-the-chart> |
| S7 | Getting started with Supercharts — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000746464-getting-started-with-supercharts> |
| S8 | TradingView Masterclass: How To Use Drawing Tools (chart idea) | Vendor content | <https://www.tradingview.com/chart/TSLA/qw8dRAeQ-TradingView-Masterclass-How-To-Use-Drawing-Tools> |
| S9 | Drawing tools available on TradingView — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000703396-drawing-tools-available-on-tradingview> |
| S10 | Keyboard shortcuts — TradingView Advanced Charts documentation | Vendor doc | <https://www.tradingview.com/charting-library-docs/latest/configuration/Shortcuts> |
| S11 | Drawings — TradingView Advanced Charts documentation | Vendor doc | <https://www.tradingview.com/charting-library-docs/latest/ui_elements/drawings> |
| S12 | How to favorite Indicators, Financials, Drawing Tools, and Timeframes? — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000662392-how-to-favorite-indicators-financials-drawing-tools-and-timeframes> |
| S13 | How to sync the charts of my layout? — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000629992-how-to-sync-the-charts-of-my-layout> |
| S14 | TradingView layouts: a quick guide — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000746975-tradingview-layouts-a-quick-guide> |
| S15 | Leveraging multi-chart layouts in your analysis — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000629990-leveraging-multi-chart-layouts-in-your-analysis> |
| S16 | Multiple-chart layout — TradingView Trading Platform documentation | Vendor doc | <https://www.tradingview.com/charting-library-docs/latest/trading_terminal/multiple-chart-layout> |
| S17 | How to sync selected charts — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000761094-how-to-sync-selected-charts> |
| S18 | More flexibility for your workspace with new layout options — TradingView Blog (May 2025) | Vendor blog | <https://www.tradingview.com/blog/en/more-chart-layout-options-52228> |
| S19 | Watchlist alerts: your trading edge — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000739708-watchlist-alerts-your-trading-edge> |
| S20 | Learn how to configure alerts — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000763312-learn-how-to-configure-alerts> |
| S21 | Introduction to TradingView alerts — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000520149-introduction-to-tradingview-alerts> |
| S22 | Mastering the TradingView watchlists — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000745825-mastering-the-tradingview-watchlists> |
| S23 | How to use price alerts — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000763313-how-to-use-price-alerts> |
| S24 | Countdown is now available on any time interval! — TradingView Blog (2020) | Vendor blog | <https://www.tradingview.com/blog/en/countdown-on-any-time-interval-16488> |
| S25 | The countdown is not displayed on the chart — TradingView Support | Vendor doc | <https://www.tradingview.com/support/solutions/43000476233-the-countdown-is-not-displayed-on-the-chart> |
| S26 | Additional methods (getServerTime, showCountdown) — TradingView datafeed docs | Vendor doc | <https://www.tradingview.com/charting-library-docs/latest/connecting_data/datafeed-api/additional-methods> |
| S27 | Layouts — Fidelity Active Trader Pro help | Vendor doc | <https://www.fidelity.com/products/atbt/help/ActiveTraderTools_Layouts_Help.html> |
| S28 | Settings (sidebars) — Fidelity Active Trader Pro help | Vendor doc | <https://www.fidelity.com/products/atbt/help/ActiveTraderTools_Settings_Help.html> |
| S29 | Charts (tabs in a chart window) — Fidelity Active Trader Pro help | Vendor doc | <https://www.fidelity.com/products/atbt/help/ActiveTraderTools_Chart_Help.html> |
| S30 | Active Trader Pro FAQs — Fidelity | Vendor doc | <https://www.fidelity.com/trading/advanced-trading-tools/active-trader-pro/faqs> |
| S31 | Fidelity Active Trader Pro Cost, Requirements & Features 2026 — Brokerage-Review | Third-party review | <https://www.brokerage-review.com/online-trading/platforms/fidelity-active-trader-pro-review.aspx> |
| S32 | Active Trader Pro (ATP) — r/fidelityinvestments | User report | <https://www.reddit.com/r/fidelityinvestments/comments/1892l4k> |
| S33 | Active Trader Pro ongoing issues — r/fidelityinvestments | User report | <https://www.reddit.com/r/fidelityinvestments/comments/1oe4pvw/active_trader_pro_ongoing_issues> |
| S34 | Active Trader Pro: Will it ever get better? — r/fidelityinvestments | User report | <https://www.reddit.com/r/fidelityinvestments/comments/wrptks> |
| S35 | What are you guys doing with Active Trader Pro? — r/fidelityinvestments | User report | <https://www.reddit.com/r/fidelityinvestments/comments/1hsvoqg> |
| S36 | Bookmap Chart — thinkorswim Learning Center | Vendor doc | <https://toslc.thinkorswim.com/center/howToTos/thinkManual/Bookmap/Bookmap-Chart> |
| S37 | Charts — thinkorswim Learning Center | Vendor doc | <https://toslc.thinkorswim.com/center/howToTos/thinkManual/charts> |
| S38 | 7 Basic thinkorswim desktop Chart Drawing Tools — Charles Schwab | Vendor doc | <https://www.schwab.com/learn/story/7-basic-thinkorswim-desktop-chart-drawing-tools> |
| S39 | Easy access to drawing tools on thinkorswim charts? — r/thinkorswim | User report | <https://www.reddit.com/r/thinkorswim/comments/11vzjxx/easy_access_to_drawing_tools_on_thinkorswim_charts> |
| S40 | How to Use Drawing Tools on Webull Desktop App — Webull Learn | Vendor doc | <https://www.webull.com/learn/courseware/sNVzS7/How-to-Use-Drawing-Tools-on-Webull-Desktop-App> |
| S41 | Webull Desktop trading platform page | Vendor page | <https://www.webull.com/trading-platforms/desktop-app> |
| S42 | Webull Advanced Charting & Analysis Tools | Vendor page | <https://www.webull.com/charts-tools> |
| S43 | Webull Desktop: A Beginner's Tour (2026) — Stock Trader Toolbox | Third-party guide | <https://stocktradertoolbox.com/tutorials/webull-desktop> |
| S44 | Utility Tools (magnet, Keep Drawing, favorites, sync) — charting.com docs | Vendor doc | <https://charting.com/docs/guide/platform/chart-widget/Utility-tools> |
| S45 | How to Stay in Drawing Mode for Several Lines in a Row — The Right Trader (updated 2026-12-19) | Third-party guide | <https://therighttrader.com/learn/chart-tools/how-to-stay-in-drawing-mode-for-several-lines-in-a-row> |
| S46 | Can a drawing tool go back to the cursor after each drawing? — OpenMarket guides | Third-party guide | <https://openmarket.xyz/learn/faq/drawings-tools/stay-in-drawing-mode> |
| S47 | How to Draw on TradingView (Tools, Shortcuts, Mobile) — FinancialTechWiz | Third-party guide | <https://www.financialtechwiz.com/post/how-to-draw-on-tradingview> |
| S48 | Complete guide to TradingView Drawing Tools — TradaMaker | Third-party guide | <https://tradamaker.com/tradingview-drawing-tools> |
| S49 | TradingView Keyboard Shortcuts — proea.app | Third-party guide | <https://proea.app/en/blog/tradingview-keyboard-shortcuts> |
| S50 | Keyboard hotkeys TradingView — TradingCode | Third-party guide | <https://www.tradingcode.net/tradingview/keyboard-hotkeys> |
| S51 | TradingView Multiple Charts: How to Show 2 to 16 — proea.app | Third-party guide | <https://proea.app/en/blog/tradingview-multiple-charts> |
| S52 | How to Add Indicators on TradingView — piptrend.com | Third-party guide | <https://piptrend.com/learn/tradingview/add-indicators> |
| S53 | TradingView Tutorial for Beginners — albrechtedge.com | Third-party guide | <https://albrechtedge.com/tradingview-guide> |
| S54 | TradingView Guide: How to Use TradingView, Area by Area — AntarTrade | Third-party guide | <https://www.antartrade.com/en/blog/tradingview-tutorial> |
| S55 | How to use the tool only once, then go back to cursor? — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/ygajm2/how_to_use_the_tool_only_once_then_go_back_to> |
| S56 | Tradingview is garbage — r/TradingView (lag while rendering candlesticks) | User report | <https://www.reddit.com/r/TradingView/comments/1woyrcp/tradingview_is_garbage/> |
| S57 | tradingview app/web version lagging, taking too long to load — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/1qf8h50/tradingview_appweb_version_lagging_taking_too> |
| S58 | Lagging interface (15–20 s to open indicator/drawing) — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/1ymj20b/lagging_interface> |
| S59 | Charts with more drawings painfully slow, even when hidden — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/10vp6c5/charts_with_more_drawings_painfully_slow_even> |
| S60 | Very laggy and buggy lately? — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/1md653g/very_laggy_and_buggy_lately/> |
| S61 | Reduce the number of chart bars — r/TradingView (bar limits per plan) | User report | <https://www.reddit.com/r/TradingView/comments/139jn1d/reduce_the_number_of_chart_bars> |
| S62 | Feature Request: Bars Amount For execution (indicator calculation over all bars) — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/jsfj51/feature_request_bars_amount_for_execution> |
| S63 | Indicators without bars limit / set the number of bars to display — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/ypnkz5/set_the_number_of_bars_to_display> |
| S64 | Most free TradingView indicators have a dirty secret (repainting) — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/1vh62w7/most_free_tradingview_indicators_have_a_dirty> |
| S65 | 4 quick checks to tell if your indicator repaints — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/1ykpox3/4_quick_checks_to_tell_if_your_indicator_repaints> |
| S66 | TradingView candles are wrong, missing wicks — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/y1r6cx/tradingview_candles_are_wrong_missing_wicks> |
| S67 | Tradingview's FALSE Prices — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/1su2qea/tradingviews_false_prices> |
| S68 | Why tradingview charts/data is not accurate?! — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/u5s4np/why_tradingview_chartsdata_is_not_accurate> |
| S69 | Urgent: Add an Option to Hide Chart Header Buttons — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/1yxql1w/subject_urgent_request_add_an_option_to_hide> |
| S70 | Trading Buttons (hide trading buttons request) — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/1ygqxqr> |
| S71 | removing zoom / scroll / rest buttons — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/mpzf58/removing_zoom_scroll_rest_buttons> |
| S72 | How do I switch back to the old user interface on the mobile app? — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/tf8kwd/how_do_i_switch_back_to_the_old_user_interface_on> |
| S73 | GPU and RAM are the most important for many charts/tabs — r/TradingView | User report | <https://www.reddit.com/r/TradingView/comments/1vsqrsc/gpu_and_ram_are_the_most_important_for> |
