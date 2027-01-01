# ADR 0005 - Sandboxed user script runtime

Status: Accepted by the owner's Electron + TypeScript rebuild directive (2027-01-01). Supersedes the legacy v1 rule against runtime scripting.

## Context
The rebuilt O-Chart must run custom indicators written in TypeScript/JavaScript first, then a documented Pine Script v5 subset, then Python, all through one plugin interface, with no file system or network access.

## Decision
- User scripts run in a Web Worker hosted by a Chromium-sandboxed Electron renderer (`sandbox: true`, `contextIsolation: true`, `nodeIntegration: false`, `webSecurity: true`, `connect-src 'self' ochart:` scoped to `ochart://renderer/` (bundled WASM assets only; `file://` and external hosts blocked).
- JavaScript/TypeScript and the Pine subset execute inside QuickJS compiled to WASM; Python executes inside Pyodide WASM with no `js` bridge, no mounted host filesystem and no socket bindings.
- The host exposes only pure bar arrays, indicator parameter values and a plot-emission callback. No `require`, `process`, `fetch`, `WebSocket`, `fs` or DOM globals are provided.
- Execution is bounded by instruction/time and memory limits; infinite loops are interrupted and reported as structured script errors.

## Consequences
- Scripts cannot perform host filesystem or network I/O through the provided API.
- WASM is a capability sandbox, not a hardened OS security boundary; untrusted or adversarial scripts should still be treated as a risk (for example CPU exhaustion within configured limits).
- Pine Script support is an original implementation of a documented subset, not TradingView's implementation; unsupported features produce clear errors.
- Pyodide (MPL-2.0) is kept as an unmodified separate package with its own licence notices.