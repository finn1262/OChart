# OChart

**Open-source, self-hostable charting software for markets** - fast charts, indicators, drawings, alerts and bar replay without lock-in to a broker, data vendor or SaaS account.

> **Status: Planning (2026-12-25).** The product and delivery plan are written and awaiting owner approval. No application code exists yet; this repository is the local `app/` code root and currently contains only this README and `.gitignore`. OChart is not affiliated with or endorsed by TradingView.

## Planned in v1

| Area | What it does |
|---|---|
| Charting core | Candles, line, area and OHLC bars, volume, linear/log scale, crosshair, multi-pane, dark/light theme, PNG export |
| Local-first workspace | Browser-only mode with IndexedDB, demo data and CSV/JSON import; optional Docker self-host with sync and backup |
| Live data | Public Binance, Coinbase and Kraken feeds; deterministic UTC timeframe aggregation; visible live/reconnecting/stale states |
| Studies | 9 built-in indicators (SMA, EMA, VWAP, Bollinger Bands, RSI, MACD, ATR, Stochastic, Volume) on a worker runtime with golden parity tests |
| Drawings | Trendline, ray, horizontal/vertical line, rectangle, Fibonacci retracement, text and measure; magnet mode; undo/redo |
| Alerts | Price-cross alerts on bar close; browser notifications locally; signed webhooks from the self-hosted server |
| Replay and layouts | Leak-free bar replay; 1/2/4 chart layouts; crosshair sync; CSV export |
| Extensibility and deploy | TypeScript SDK beta for data adapters and indicator definitions; Docker Compose self-host; static local build |

## Proposed stack

TypeScript strict, React + Vite, custom Canvas 2D engine, Web Workers, Fastify, PostgreSQL, pnpm + Turborepo workspace, Docker. The final stack and pinned versions are confirmed in M0 (after plan approval).

## Repository scope

This GitHub repository tracks **only files inside the local `app/` folder**. Workspace-root planning docs (`overview.md`, `plan.md`, `index.md`, `AGENTS.md`) live outside the repository and are not published yet. Implementation starts with milestone M0 once the plan is approved; code, configs, tests, deploy files and public docs (ADRs, contributing, security, changelog, user guides) will be added inside `app/` as they are created.

## Status and roadmap

- **Now:** planning. Decisions D1-D5 and D7 await owner approval; D6 is resolved (public repo, only `app/` tracked).
- **Next:** M0 - workspace scaffold, quality gates, benchmark harness and the engine build-vs-adopt spike.
- **Public beta:** `v0.1.0-beta.1` after M6 (self-host, SDK, docs and security pass).
- **v1.0.0:** after beta hardening in M7. Rough estimate: 20-25 weeks for 1-2 developers.

## Contributing

Code contributions are not open yet. Implementation starts after plan approval; `CONTRIBUTING.md` and good-first issues will follow with M0.

## License

Not yet added. The plan proposes `AGPL-3.0-only` for the app/server and `Apache-2.0` for reusable packages (pending owner approval). Until license files are committed, no license is granted.