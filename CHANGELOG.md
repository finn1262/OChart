# Changelog

## 0.2.0 - Unreleased

- Rebuilt O-Chart as an Electron + strict TypeScript cross-platform workstation (Windows, macOS, Linux), dark mode only.
- Preserved the legacy Rust implementation at tag `legacy-rust` and branch `backup/legacy-rust`; see [PLAN.md](docs/PLAN.md).
- Added hardened main/renderer split (`contextIsolation`, `sandbox`, `nodeIntegration: false`, CSP `connect-src 'self'` scoped to the dedicated `ochart://renderer/` custom scheme (bundled WASM assets only; `file://` and external hosts blocked)) and validated `contextBridge` IPC with venue host allowlist, atomic checksummed workspace persistence, licence/advisory/secret gates and Playwright running-app QA.
- Added own Canvas2D chart renderer, UTC timeframe aggregation, seven keyless venue adapters, dark UI shell, multi-chart layouts, watchlist, drawing tools, built-in indicators and sandboxed script runtimes.