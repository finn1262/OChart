# Architecture

## Process model

- **Main process (`src/main/`)** owns the window, filesystem, dialogs and all outbound network access. It has full Node capability and is never exposed to the renderer.
- **Renderer process (`src/renderer/`)** runs with `contextIsolation: true`, `sandbox: true`, `nodeIntegration: false`, `webSecurity: true` and CSP `connect-src 'self'` scoped to the dedicated `ochart://renderer/` custom scheme (bundled WASM assets only; `file://` and external hosts blocked). It has no direct network or disk access; all privileged operations go through a narrow frozen `contextBridge` API (`OChartBridge`).
- **Preload (`src/main/preload.ts`)** is compiled to CommonJS (`dist/preload/main/preload.js`) because Electron sandboxed preloads do not load ESM.

## Module boundaries

| Module | Responsibility | Allowed dependencies |
|---|---|---|
| `src/shared/` | Domain types, interface contracts (`DataAdapter`, `IndicatorPlugin`, `ScriptRuntime`, `WorkspaceStore`, `OChartBridge`, `ChartController`, `DataEngine`, `IndicatorService`) | none |
| `src/main/` | Electron window, security policy, validated IPC, host allowlist, atomic workspace persistence | `src/shared/`, Node/Electron |
| `src/data/` | Timeframes, aggregation, `SeriesStore`, gap recovery, venue adapters, CSV/JSON import, `LiveFeed` | `src/shared/`, `window.ochart` |
| `src/chart/` | Canvas2D renderer, viewport, scales, Heikin Ashi, crosshair, interaction, data-space drawings | `src/shared/`, DOM Canvas2D |
| `src/indicators/` | Nine built-ins, plugin registry, QuickJS/Pyodide WASM workers, Pine subset transpiler | `src/shared/`, WASM |
| `src/ui/` | Dark shell, toolbar, drawing rail, layout grid, watchlist, dialogs, shortcuts, inline SVG icons | `src/shared/`, DOM |
| `src/renderer/` | Composition root wiring UI, chart, data and indicators | all renderer-side modules |

Dependencies point inward; renderer-side modules never import Node APIs or `src/main/`.

## Data flow

1. Main process fetches REST history and opens allowlisted WebSocket connections via `OChartBridge`. Debug/manual redirects are re-validated against the venue host allowlist; response sizes, socket counts and message sizes are capped.
2. `src/data/` normalizes trades and bars into UTC epoch-ms buckets, keeps forming bars separate from closed history, detects gaps and merges backfills without duplicates.
3. `src/chart/` renders only the visible bar range from typed arrays; when more than one bar maps to a pixel it uses a cached per-pixel min/max envelope. Static history and overlay (crosshair + drawings) are separate canvases.
4. `src/indicators/` computes built-ins and user scripts off the UI thread and returns plot arrays aligned to bars.

## Persistence

Workspace state is versioned (`version: 1`), written through an append-only `journal.jsonl` and an atomic `workspace.json` snapshot (temp file, fsync, rename) with a SHA-256 checksum. Corrupt snapshots are quarantined to `workspace.corrupt.<timestamp>.json` and never crash the app. Payloads and document structure are validated before writing.

## Security

See [SECURITY.md](../SECURITY.md) and [ADR 0005](adr/0005-script-sandbox.md). User scripts run inside WASM capability runtimes (QuickJS for JavaScript/TypeScript and the Pine subset; Pyodide for Python) in a Web Worker hosted by a sandboxed renderer, with no host filesystem or network functions exposed and bounded execution time. WASM is a capability boundary, not a hardened OS security boundary; this limitation is documented explicitly.

## Performance strategy

- Visible-range culling and cached min/max envelopes for 100,000 bars.
- Coalesced live bar updates commit once per animation frame; in-place forming-bar updates avoid copying the full series.
- Heavy parsing, aggregation and script execution are designed to run in main/worker contexts; script execution runs in Web Workers, and live-bar updates are coalesced to one animation-frame commit. Full worker offloading of CSV/JSON parsing is a follow-up.