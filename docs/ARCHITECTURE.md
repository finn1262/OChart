# Architecture

## Process model

- **Main process (`src/main/`)** owns the window, filesystem, dialogs and all outbound network access. It has full Node capability and is never exposed to the renderer.
- **Renderer process (`src/renderer/`)** runs with `contextIsolation: true`, `sandbox: true`, `nodeIntegration: false`, `webSecurity: true` and CSP `connect-src 'self'` scoped to the dedicated `ochart://renderer/` custom scheme (bundled WASM assets only; `file://` and external hosts blocked). It has no direct network or disk access; all privileged operations go through a narrow frozen `contextBridge` API (`OChartBridge`).
- **Preload (`src/main/preload.ts`)** is compiled to CommonJS (`dist/preload/main/preload.js`) because Electron sandboxed preloads do not load ESM.

## Module boundaries

| Module | Responsibility | Allowed dependencies |
|---|---|---|
| `src/shared/` | Domain types, interface contracts (`DataAdapter`, `IndicatorPlugin`, `ScriptRuntime`, `WorkspaceStore`, `OChartBridge`, `ChartController`, `DataEngine`, `IndicatorService`), alert IPC channel allowlist | none |
| `src/main/` | Electron window, security policy, validated IPC (`assertSender`), host allowlist, atomic workspace persistence, alert manager IPC | `src/shared/`, `src/alerts/`, Node/Electron |
| `src/alerts/` | Bar-close price-cross engine, rule validation, dedupe, SSRF checks, HMAC-SHA256 signed webhook delivery, redacted log | `src/shared/`, Node/Electron |
| `src/data/` | Timeframes (including distinct range identities), aggregation, `SeriesStore`, gap recovery, venue adapters, CSV/JSON import, `LiveFeed`, local bar cache | `src/shared/`, `window.ochart` |
| `src/chart/` | Canvas2D renderer with separate oscillator lanes, viewport, scales, Heikin Ashi, crosshair, interaction, data-space `DrawingStore` with undo | `src/shared/`, `src/indicators/panes.ts` (layout types only), DOM Canvas2D |
| `src/indicators/` | Nine built-ins, plugin registry, QuickJS/Pyodide WASM workers, Pine subset transpiler, settings normalization, oscillator pane layout | `src/shared/`, WASM |
| `src/replay/` | No-lookahead `ReplayView`, elapsed-time `ReplayScheduler` over closed bars | `src/shared/` |
| `src/ui/` | Dark shell, toolbar, drawing rail, layout grid, watchlist/object tree, settings/indicator/feature dialogs, context menus, shortcuts, inline SVG icons | `src/shared/`, `src/chart/`, `src/indicators/`, `src/alerts/`, `src/replay/`, DOM |
| `src/renderer/` | Composition root wiring UI, chart, data and worker-probed indicators | all renderer-side modules |

Dependencies point inward; renderer-side modules never import Node APIs or `src/main/`.

## Data flow

1. Main process fetches REST history and opens allowlisted WebSocket connections via `OChartBridge`. Debug/manual redirects are re-validated against the venue host allowlist; response sizes, socket counts and message sizes are capped.
2. `src/data/` normalizes trades and bars into UTC epoch-ms buckets, keeps forming bars separate from closed history, detects gaps and merges backfills without duplicates.
3. `src/chart/` renders only the visible bar range from typed arrays; when more than one bar maps to a pixel it uses a cached virtual-column min/max envelope whose columns are anchored to `floor(barIndex * barSpacing)` and sampled at pixel centres (`firstVisibleIndex * barSpacing + column`), matching `TimeMapper` for bars, grids, plots, drawings and crosshair. Columns without data render nothing, and envelope-mode autoscale fits the exact visible bar slice from the same pyramid used for rendering. Static history and overlay (crosshair + drawings) are separate canvases. Drawing tools are one-shot by default (the controller notifies `onToolComplete` and clears to the cursor unless stay-in-drawing mode is enabled), anchors store data-space time/price and project across gaps via adjacent-bar interpolation (Ctrl/Meta snaps prices to hovered bar OHLC; magnet remains separate), selection is synchronised with the Objects panel through `onSelectionChange`/`setSelectedDrawing`, Esc cancels drafts before exiting a tool, and drag/resize gestures commit as a single undo step.
4. `src/indicators/` computes built-ins and user scripts (worker-probed QuickJS/Pyodide WASM with a main-thread sandbox fallback) and returns `IndicatorResult` plots aligned to bars. The shell resolves declared inputs and `style.<key>` overrides via `resolveIndicatorConfiguration`, surfaces structured compute errors, and uses `computeStudyPanes`/`studyPaneRects` to draw `pane` studies in stacked normalized lanes while overlay plots stay on the price rect.
5. Closed bars (never forming bars) are evaluated for bar-close alerts with the active pane's `{ venue, symbol, timeframe }` series key. Replay uses `ReplayScheduler` + `ReplayView` over closed bars only, exposing no bar to the right of the cursor and jumping back to realtime on demand.

## Persistence

Workspace state is versioned (`version: 1`), written through an append-only `journal.jsonl` and an atomic `workspace.json` snapshot (temp file, fsync, rename) with a SHA-256 checksum. Writes to the same target are serialized, a failed atomic write removes its temp file, and abandoned `*.pid.timestamp[.seq].tmp` files older than 5 minutes are cleaned on load. The shell debounces workspace saves (300 ms) and flushes any pending save on `pagehide`/`visibilitychange`, on `beforeunload`, and through a main-process close handshake (`window.__ochartFlushBeforeClose`, 1.5 s timeout) so closing the window never drops the last edit.

Corrupt snapshots are quarantined under collision-proof names (`workspace.corrupt.<timestamp>.<pid>.<seq>.<random>.json`, never overwriting an existing file) and the corrupt active `workspace.json`/`alerts.json` is removed after it has been safely copied, so a recovered snapshot is not re-quarantined on every launch. Corrupt alert state is quarantined as `alerts.corrupt.<timestamp>.<pid>.<seq>.<random>.json`. Quarantine warning lifecycle: `workspace:status` returns only fresh corruption and runtime warnings recorded in the current session, and the alert strip (`role=alert`) re-raises for new warnings even after a dismissal. Already-recovered quarantine files from previous sessions are moved to `workspace/quarantine-archive/` at load and are never re-reported, so a clean profile shows zero warnings across repeated launches; archived files remain on disk for inspection. Sidecar files store chart appearance (`appearance.json`), layout linking and split ratios (`layout-links.json`), cached bars (`cache/`), and user scripts with `scripts/index.json`. Payloads and document structure are validated before writing.

Playwright E2E launches and the packaged smoke script run against unique temporary `--user-data-dir` profiles (cleaned up afterward) and never read or write the real user profile. When `OCHART_E2E_USER_DATA_DIR` is set, main verifies `app.getPath('userData')` matches it and aborts otherwise.

## Security

See [SECURITY.md](../SECURITY.md) and [ADR 0005](adr/0005-script-sandbox.md). User scripts run inside WASM capability runtimes (QuickJS for JavaScript/TypeScript and the Pine subset; Pyodide for Python) in a Web Worker hosted by a sandboxed renderer, with no host filesystem or network functions exposed and bounded execution time. WASM is a capability boundary, not a hardened OS security boundary; this limitation is documented explicitly.

The frozen `OChartBridge` is extended additively with `readImportFile` (`import:read`), `writeExportFile` (`export:write`), `workspaceStatus` (`workspace:status`) and `alertInvoke`. `alertInvoke` is restricted to exactly the eight `alerts:*` channels registered by `bindAlertIpc` (`ALERT_IPC_CHANNELS`); no arbitrary-channel invoker is exposed. All handlers keep `assertSender`, CSP and the host allowlist unchanged. Webhook secrets stay memory/env-only and delivery logs are redacted.

## Performance strategy

- Visible-range culling and cached min/max envelopes for 100,000 bars.
- Coalesced live bar updates commit once per animation frame; in-place forming-bar updates avoid copying the full series.
- User scripts execute in worker-probed QuickJS/Pyodide WASM Web Workers with a main-thread sandbox fallback; closed-history disk caching avoids duplicate REST history fetches, and forming-bar commits update only the tail bar/envelope/dirty column. Full worker offloading of CSV/JSON parsing and trade-derived forming-bar aggregation remains a follow-up.