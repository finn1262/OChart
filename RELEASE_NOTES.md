# O-Chart 0.3.0

Cross-platform, local-first charting workstation built with Electron and strict TypeScript (dark mode only).

## Installers

- **Windows installer:** `O-Chart-0.3.0-win-x64.exe` (NSIS per-user installer)
- **Windows portable:** `O-Chart-0.3.0-win-x64-portable.exe` (no installation required; extracts to a temporary directory on launch)
- **macOS:** `O-Chart-0.3.0-mac-x64.dmg` and `O-Chart-0.3.0-mac-arm64.dmg`
- **Linux:** `O-Chart-0.3.0-linux-x86_64.AppImage` and `O-Chart-0.3.0-linux-amd64.deb`
- `SHA256SUMS.txt` contains SHA-256 checksums for the published release assets.

## What works

- Canvas2D chart engine with candles, OHLC bars, line, area, Heikin Ashi and volume; pan, cursor-anchored zoom, crosshair, price/time scales, drawings and 100,000-bar viewport culling.
- Tick, seconds, minutes and higher UTC-aligned timeframes aggregated from raw trades where available; forming bars kept separate from closed history; gap recovery and reconnect backoff.
- Seven keyless public crypto venues (Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit), DEMO feed and CSV/JSON import; no bundled keys or secrets.
- Multi-chart 1/2/4 layouts, resizable panels, symbol search, watchlist, drawing tools, settings and versioned local workspace persistence.
- Nine built-in indicators plus TypeScript/JavaScript, Pine Script v5 subset and Python scripts through one plugin contract in WASM sandboxes with no filesystem or network host access.
- Main/renderer isolation: `contextIsolation` and `sandbox` on, `nodeIntegration` off, dedicated `ochart://renderer/` origin, CSP blocking external hosts and `file://` reads, validated `contextBridge` IPC.

## Verification

- `npm run check`: lint, strict TypeScript typecheck, Vitest unit/property/golden tests, licence audit, runtime advisory audit, secret scan and build.
- `npm run test:e2e`: Playwright running-app QA against both dev and packaged Windows executables.
- Windows CI (`build-win`): builds the NSIS installer and portable exe, smoke-launches the unpacked and portable executables, runs packaged running-app QA and uploads both `.exe` artifacts.
- 100,000-bar pan/zoom CPU command-emission benchmark: median p95 4.5 ms (candles), 2.2 ms (Heikin Ashi) against the 16.7 ms budget.

## Known limitations

- WASM script sandboxes are capability boundaries, not hardened OS isolation; CPU/memory limits apply.
- Installers are unsigned (no code-signing certificate bundled); macOS and Linux installers are built on native CI runners.
- Live venue behaviour is covered by synthetic provider-shaped fixtures in CI; real endpoints require network access and are subject to venue terms.
- Legacy Rust application is preserved at tag `legacy-rust` and branch `backup/legacy-rust`.