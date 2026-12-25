# OChart

**Open-source, native, local-first charting workstation for Windows** - fast candlestick charts, indicators, drawings, alerts and leak-free bar replay, built from scratch in Rust. No browser, no WebView, no Electron, no account, no server, no lock-in.

> **Status: M0 (started 2026-12-25) - foundations in progress.** The owner approved plan v2.0: Rust, our own Direct3D 11 renderer, chart engine and UI toolkit, and a from-scratch data stack. The Cargo workspace is scaffolded with crate boundary gates and a **placeholder information fetcher** that emits deterministic synthetic OHLCV bars as chart-ready CSV. The owner supplied the keyless public source research (2026-12-25): [ADR 0004](docs/adr/0004-keyless-data-sources.md) records the keyless-first policy and [docs/data-sources.md](docs/data-sources.md) the source catalogue. Real venue adapters arrive in M4; no live network fetching exists yet. Requires Rust 1.100.1 with the `x86_64-pc-windows-gnu` host (pinned in `rust-toolchain.toml`) and a GNU linker (`gcc`/`ld`) on `PATH`. OChart is not affiliated with or endorsed by TradingView.

## What works today

- **Placeholder information fetcher** - validated bar/series/timeframe types in `ochart-core`, the `DataAdapter` contract in `ochart-sdk`, deterministic normalization in `ochart-data`, and a deterministic synthetic `PlaceholderAdapter` in `ochart-adapters`.
- **Runnable CLI** - `ochart fetch` prints chart-ready CSV (`time,open,high,low,close,volume,state`) from the placeholder source.
- **Quality gates** - `cargo xtask check` runs rustfmt, clippy (`-D warnings`), workspace tests, a `cargo metadata` + source-scan crate boundary check, `cargo deny` and gitleaks. CI runs `cargo xtask check` and `cargo xtask build`. `test-ui`, `bench`, `package` and `verify` exist, with honest M0 placeholders where later milestones own the work.
- **Repository hygiene** - CI workflow on Windows, issue and PR templates, CODEOWNERS, ADR 0001 (architecture), ADR 0003 (license) and the DCO contribution workflow.

## Try the placeholder fetcher

```powershell
cargo xtask check
cargo run -p ochart -- fetch --symbol BTCUSD --timeframe 1m --bars 5
cargo run -p ochart -- fetch --help
```

- Defaults: source `placeholder`, venue `DEMO`, symbol `BTCUSD`, timeframe `1m`, 120 bars, end time `2026-01-01T00:00:00Z` (`--end-time-ms` overrides it).
- `--bars` accepts `0..=100000`; `--bars 0` prints only the CSV header.
- Supported timeframes: `1m`, `5m`, `15m`, `30m`, `1h`, `4h`, `1d`, `1w`.
- The output is deterministic synthetic demo data, not market data. When at least one bar is requested, the final row is the provisional forming bar (`state=forming`); closed history rows are `state=closed`.

## Repository layout

| Path | Purpose |
|---|---|
| `crates/ochart-core` | Time, timeframe, bar and series types plus validation invariants (Apache-2.0) |
| `crates/ochart-sdk` | Public extension contracts: `DataAdapter`, requests, sink, capability descriptor (Apache-2.0) |
| `crates/ochart-data` | Normalization (sort, dedupe) and later aggregation, gap recovery, import and `.ochb` (Apache-2.0) |
| `crates/ochart-adapters` | Data adapters; currently the deterministic `PlaceholderAdapter` (AGPL-3.0-only) |
| `crates/ochart-*` | Remaining planned crates scaffolded as boundary-checked stubs (engine, gfx, text, render, platform, ui, storage, alerts, replay, indicators, net) |
| `apps/ochart` | Composition root; currently the `ochart fetch` CLI (AGPL-3.0-only) |
| `xtask` | Repository automation and gates; uses `serde_json` to read `cargo metadata` for the boundary check (AGPL-3.0-only) |
| `docs/adr` | Architecture, keyless data sources and license decision records (ADRs 0001, 0003, 0004) |
| `docs/data-sources.md` | Keyless-first source catalogue: classes, endpoints, limits, terms snapshot and delivery waves (2026-12-25) |
| `fixtures/`, `bench/` | Planned deterministic fixtures and benchmark harness |

## Planned in v1

| Area | What it does |
|---|---|
| Native Windows app | Windows 10 (22H2) and Windows 11 x64 desktop application; per-user installer and portable zip; single small executable; dark/light themes; per-monitor DPI; keyboard-first with UI Automation accessibility for core controls |
| Charting core | Candles, line, area and OHLC bars, volume, linear/log price scale, crosshair, multi-pane with draggable splitters, PNG export |
| Local-first workspace | Watchlists, saved layouts, studies, drawings and alerts in versioned local files with crash-safe journal, recovery and forward migrations; CSV/JSON import; synthetic demo data; no account or server required |
| Live data | Keyless public feeds with no key or account: Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid and Deribit (wave 1); deterministic UTC timeframe aggregation; gap detection and refetch; visible live/reconnecting/stale/delayed/offline states. Polymarket history/WS and more keyless venues are tracked fast-follows; keyless data is for private local use, not redistribution |
| Studies | 9 built-in indicators (SMA, EMA, VWAP, Bollinger Bands, RSI, MACD, ATR, Stochastic, Volume) on a parallel incremental runtime with golden parity tests |
| Drawings | Trendline, ray, horizontal/vertical line, rectangle, Fibonacci retracement, text and measure; magnet mode; undo/redo; data-space anchors |
| Alerts | Price-cross alerts on bar close; native Windows notifications and sound; signed (HMAC-SHA256) webhooks from the app with retries and a delivery log; dedupe persisted across restarts |
| Replay, layouts and exports | Leak-free bar replay with play/pause/step/speeds; 1/2/4 chart layouts; crosshair sync; PNG, CSV and workspace export |
| Extensibility and packaging | Rust SDK beta for data adapters and indicator definitions (compile-in extensions); Inno Setup installer + portable zip + SHA-256 |

## Planned stack (from scratch, Rust)

- **Language:** Rust 2024 edition, Cargo workspace (`crates/ochart-*`, `apps/ochart`, `xtask`).
- **Platform:** Win32/WinRT through the official `windows` crate, isolated in `ochart-platform-windows`.
- **Rendering:** our own 2D GPU renderer on Direct3D 11 + DXGI with our own HLSL shaders behind `ochart-gfx`; our own CPU reference rasterizer for deterministic tests.
- **Text:** DirectWrite for shaping and glyph rasterization behind `ochart-text`; our own layout, caret and caching logic.
- **UI:** our own UI toolkit in `ochart-ui` - no third-party UI framework.
- **Chart engine:** our own engine (scales, axes, panes, series, crosshair, drawing geometry, replay view, display lists).
- **Data and storage:** our own HTTP/1.1 + WebSocket clients over TLS, venue adapters, normalization, aggregation, gap recovery, CSV/JSON import, columnar `.ochb` bar cache, versioned workspace files with journal. No database and no server.
- **Foundation crates only:** `windows`, TLS (rustls or Windows SChannel), serde/serde_json, SHA-256/HMAC (RustCrypto or Windows CNG), and dev-only test/bench crates. No charting, UI, windowing, async-runtime or webview libraries.
- **Portability:** all product logic lives in platform-agnostic crates; Linux/macOS ports later replace only the platform, GPU and text backends.

## Roadmap

- **Now:** M0 - foundations, toolchain, crate scaffold, gates, ADRs and the placeholder information fetcher are in place. Remaining M0 work is tracked in issues #3 (Spike A: Direct3D 11 renderer), #4 (Spike B: own UI primitives), #5 (Spike C: TLS WebSocket), #6 (fixture generator and benchmark harness) and #7 (UI design tokens and wireframes). The owner-directed keyless data policy is recorded in [ADR 0004](docs/adr/0004-keyless-data-sources.md); M4 wave-1 keyless crypto adapters are tracked in #9, with fast-follows in #10-#12.
- **Then:** M1 platform/GPU/text -> M2 chart engine core -> M3 UI toolkit and app shell -> M4 data engine, live feeds and import -> M5 studies -> M6 drawings and alerts -> M7 replay, layouts and exports -> M8 SDK beta, docs, installer and public beta `v0.1.0-beta.1` -> M9 beta hardening and `v1.0.0`.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Every change in this repository starts as a GitHub Issue, lands through a Pull Request from a topic branch/worktree, needs an independent review approval and green required checks, and merges with squash merge into protected `main`.

## Security

See [SECURITY.md](SECURITY.md). Report vulnerabilities privately through GitHub security advisories.

## License

- The application as a whole and non-reusable crates: `AGPL-3.0-only` (see [LICENSE](LICENSE)).
- Reusable crates listed in [docs/adr/0003-license.md](docs/adr/0003-license.md): `Apache-2.0` (see [LICENSE-APACHE](LICENSE-APACHE)).
- Contributions require DCO sign-off; no CLA.

OChart is not affiliated with or endorsed by TradingView.
