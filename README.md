# O-Chart

Open-source, local-first charting workstation for Windows, macOS and Linux, built with Electron and strict TypeScript.

O-Chart is an independent project with its own name, icon, dark palette and interface. It is not affiliated with TradingView and copies no TradingView code, assets or branding.

## Features

- **Charts:** candles, hollow candles, OHLC bars, line, area, Heikin Ashi and a volume lane; pan, cursor-anchored zoom, crosshair, axis drag/reset, context menus, price and time scales (linear, log, percent, indexed, invert), display timezone and bar spacing; visible-range culling and per-pixel envelopes for 100,000 bars.
- **Timeframes:** tick, seconds, minutes, hours, days, weeks, months, custom intervals, favourites and range presets; forming candles built from trade streams with kline close confirmation; never invents ticks from larger candles; forming bars stay separate from closed history.
- **Data:** seven keyless public crypto venues (Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit) plus a deterministic DEMO feed and CSV/JSON import/export; paginated history returning 500 closed candles plus the forming bar where the venue has that history, native weekly/monthly candles with venue calendar anchors, trade-derived tick/seconds candles, local disk bar cache, queued WebSocket subscriptions until OPEN, heartbeat/ACK checks, capped-backoff reconnect, gap refetch and explicit feed states. No bundled API keys or secrets.
- **Workspace:** 1/2/4 resizable chart layouts with linked symbols/timeframes, symbol search, watchlist, 23 drawing tools with data-space anchors, selection, editing, magnets and undo/redo, settings and saved layouts in versioned local files with corrupt-file quarantine.
- **Indicators:** nine built-in studies with descriptor-driven inputs/styles and separate oscillator panes, plus custom TypeScript/JavaScript, Pine Script v5 subset and Python indicators through one plugin contract running in a worker-probed WASM sandbox with no filesystem or network access, with script persistence and edit/recompile/delete.
- **Workflows:** closed-bar price alerts with HMAC-SHA256 signed webhooks and SSRF validation, bar replay over closed bars, and low-latency trade-derived live updates (measured running-app message-to-screen p95 19.05 ms on live Binance BTCUSDT 1m, and 62-70 ms p95 with 10,000+ injected bars at 1s/1m/5m; exchange-event-to-screen not measured).
- **Dark mode only.**

## Quick start

```bash
npm ci
npm run check          # lint, typecheck, tests, licence audit, advisory audit, secret scan, build
npm run dev            # run the Electron app
npm run test:e2e       # run the Playwright running-app QA
npm run package        # build installers for the current OS

# Opt-in live history accuracy check against exchange public APIs (network; not in CI)
$env:OCHART_LIVE_VERIFY=1; node scripts/live-verify-history.mjs   # bash: OCHART_LIVE_VERIFY=1 node scripts/live-verify-history.mjs
```

## Installers

Version 0.3.1 release assets (built on native CI runners):

- **Windows:** `O-Chart-0.3.1-win-x64.exe` (NSIS per-user installer) and `O-Chart-0.3.1-win-x64-portable.exe` (portable, no install required).
- **macOS:** `O-Chart-0.3.1-mac-x64.dmg` and `O-Chart-0.3.1-mac-arm64.dmg`.
- **Linux:** `O-Chart-0.3.1-linux-x86_64.AppImage` and `O-Chart-0.3.1-linux-amd64.deb`.

Builds are unsigned; published release assets are accompanied by `SHA256SUMS.txt`.

## Documentation

- [ARCHITECTURE.md](docs/ARCHITECTURE.md) — modules, boundaries, IPC, persistence and security model.
- [INDICATORS.md](docs/INDICATORS.md) — built-ins, plugin interface, supported script languages and sandbox limits.
- [PLAN.md](docs/PLAN.md) — rebuild plan, library evaluation, milestones and risks.
- [CONTRIBUTING.md](CONTRIBUTING.md) — issue/branch/PR workflow and engineering rules.
- [THIRD-PARTY-NOTICES.md](docs/third-party-notices.md) — dependency licences.
- [docs/research/](docs/research/README.md) — qualitative UX research, measured performance baseline, click counts and scaling evidence (issue #237).
- [CHANGELOG.md](CHANGELOG.md) — release history.

## Privacy and licensing

No telemetry, analytics, accounts or automatic uploads. Workspace files stay on your machine. Licensed under [AGPL-3.0-only](LICENSE).