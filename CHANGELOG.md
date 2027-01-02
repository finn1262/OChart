# Changelog

## 0.3.1

- Bound Canvas2D rendering to the shared appearance token set (`chartThemeFromColors`); personalised background/up/down/grid/crosshair colours now update charts, volume and indicators consistently with DOM, persist across restarts, and are restored by a new **Reset to defaults** action in Chart settings (Closes #224).
- Consumed `atomicWrite` rejection before per-target queue cleanup to prevent derived unhandled rejections (Closes #223).

## 0.3.0

- Added a Windows portable executable (`O-Chart-0.3.0-win-x64-portable.exe`) alongside the NSIS per-user installer (`O-Chart-0.3.0-win-x64.exe`); both are built on Windows CI, smoke-launched and uploaded as separate artifacts (Refs #214).
- Running-app QA and feature work since 0.2.0: trade-derived forming candles, local disk bar cache, incremental live commits, range timeframes, import/export, alerts, replay, drawing catalogue, settings and oscillator indicator panes.

## 0.2.0

- Rebuilt O-Chart as an Electron + strict TypeScript cross-platform workstation (Windows, macOS, Linux), dark mode only.
- Preserved the legacy Rust implementation at tag `legacy-rust` and branch `backup/legacy-rust`; see [PLAN.md](docs/PLAN.md).
- Added hardened main/renderer split (`contextIsolation`, `sandbox`, `nodeIntegration: false`, CSP `connect-src 'self'` scoped to the dedicated `ochart://renderer/` custom scheme (bundled WASM assets only; `file://` and external hosts blocked)) and validated `contextBridge` IPC with venue host allowlist, atomic checksummed workspace persistence, licence/advisory/secret gates and Playwright running-app QA.
- Added own Canvas2D chart renderer, UTC timeframe aggregation, seven keyless venue adapters, dark UI shell, multi-chart layouts, watchlist, drawing tools, built-in indicators and sandboxed script runtimes.