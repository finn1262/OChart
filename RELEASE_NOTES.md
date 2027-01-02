# O-Chart 0.3.1

Patch release on top of 0.3.0: shared appearance tokens for Canvas2D + DOM, a Reset to defaults action in Chart settings, and safer atomic workspace writes.

## Installers

- **Windows installer:** `O-Chart-0.3.1-win-x64.exe` (NSIS per-user installer)
- **Windows portable:** `O-Chart-0.3.1-win-x64-portable.exe` (no installation required)
- **Linux:** `O-Chart-0.3.1-linux-x86_64.AppImage` and `O-Chart-0.3.1-linux-amd64.deb`
- `SHA256SUMS.txt` contains SHA-256 checksums for the published release assets.
- macOS `.dmg` artifacts are built on native CI (`build-mac`) but are not attached to this release due to artifact transfer size.

## Changes in 0.3.1

- **#224:** Canvas2D renderer now derives its palette from the same persisted appearance record as DOM (`chartThemeFromColors`), including 38%-alpha volume roles; Chart settings gains **Reset to defaults**.
- **#223:** atomic workspace write queue cleanup no longer creates a derived unhandled rejection.

## Carried from 0.3.0

- Default `BTCUSDT · BINANCE` pane loads real Binance data, canonical uppercase catalog venues and lazy venue discovery (#208).
- Bounded dismissible quarantine strip (#209), dark design system and collapsible side/bottom panels with grouped More menu (#210, #211).
- Live trade-derived 1R–1000R range bars (#212) and canvas drawing/study context-menu hit-testing (#213).
- Portable Windows exe alongside NSIS installer (#214).
- Evidence and benchmarks: `docs/DESIGN.md`, `docs/evidence.md`, `bench/latency/targets.mjs`.

## Verification

- Clean clone: `npm ci`, `npm run check` (407 Vitest tests, lint, strict TypeScript, licence/advisory/secret audits, build) and `npx playwright test` (24/24 running-app E2E, including canvas pixel personalisation/reset).
- Windows CI `build-win`: builds and smoke-launches the unpacked, installed and portable executables, and runs packaged running-app QA.

## Known limitations

- WASM script sandboxes are capability boundaries, not hardened OS isolation.
- Installers are unsigned; Windows 125%/150% OS display scaling, hardware compositor presentation latency and clean-VM manual installer checks remain unverified (see `docs/evidence.md`).
