# O-Chart

Open-source, local-first charting workstation for Windows, macOS and Linux, built with Electron and strict TypeScript.

O-Chart is an independent project with its own name, icon, dark palette and interface. It is not affiliated with TradingView and copies no TradingView code, assets or branding.

## Features

- **Charts:** candles, OHLC bars, line, area, Heikin Ashi and a volume lane; pan, cursor-anchored zoom, crosshair, price and time scales (linear, log, percent, indexed, invert); visible-range culling and per-pixel envelopes for 100,000 bars.
- **Timeframes:** tick, seconds, minutes, hours, days, weeks and months; aggregation from raw trades where available; never invents ticks from larger candles; forming bars stay separate from closed history.
- **Data:** seven keyless public crypto venues (Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit) plus a deterministic DEMO feed and CSV/JSON import; reconnect backoff, gap refetch and explicit feed states. No bundled API keys or secrets.
- **Workspace:** 1/2/4 resizable chart layouts, symbol search, watchlist, drawing tools with data-space anchors, settings and saved layouts in versioned local files.
- **Indicators:** built-in studies with editable inputs/styles, plus custom TypeScript/JavaScript, Pine Script v5 subset and Python indicators through one plugin contract running in a WASM sandbox with no filesystem or network access.
- **Dark mode only.**

## Quick start

```bash
npm ci
npm run check          # lint, typecheck, tests, licence audit, advisory audit, secret scan, build
npm run dev            # run the Electron app
npm run test:e2e       # run the Playwright running-app QA
npm run package        # build installers for the current OS
```

## Documentation

- [ARCHITECTURE.md](docs/ARCHITECTURE.md) — modules, boundaries, IPC, persistence and security model.
- [INDICATORS.md](docs/INDICATORS.md) — built-ins, plugin interface, supported script languages and sandbox limits.
- [PLAN.md](docs/PLAN.md) — rebuild plan, library evaluation, milestones and risks.
- [CONTRIBUTING.md](CONTRIBUTING.md) — issue/branch/PR workflow and engineering rules.
- [THIRD-PARTY-NOTICES.md](docs/third-party-notices.md) — dependency licences.
- [CHANGELOG.md](CHANGELOG.md) — release history.

## Privacy and licensing

No telemetry, analytics, accounts or automatic uploads. Workspace files stay on your machine. Licensed under [AGPL-3.0-only](LICENSE).