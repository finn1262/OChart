# OChart

**Open-source, native, local-first charting workstation for Windows** - fast candlestick charts, indicators, drawings, alerts and leak-free bar replay, built from scratch in Rust. No browser, no WebView, no Electron, no account, no server, no lock-in.

> **Status (2026-12-26, development branch for `v0.1.0-beta.1`):** the core is merged and tested at crate level - M0 foundations, and the M1-M7 product crates: networking (`ochart-net`), data engine (`ochart-data`), seven wave-1 keyless venue adapters (`ochart-adapters`), nine built-in studies and the indicator runtime (`ochart-indicators`), storage (`ochart-storage`), chart engine and replay (`ochart-engine`, `ochart-replay`), bar-close alerts and signed webhooks (`ochart-alerts`), renderer/CPU rasterizer/Direct3D 11 backend (`ochart-render`, `ochart-gfx`, `ochart-gfx-d3d11`), and platform/text foundations (`ochart-platform`, `ochart-text`, `ochart-platform-windows`, `ochart-text-directwrite`). This branch (issue #27) adds the M8 deliverables that do not depend on the UI shell: **SDK beta examples** (`examples/example-adapter`, `examples/example-indicator`), **release packaging** (`cargo xtask package`: portable zip, Inno Setup per-user installer, SHA-256 sums, packaged-exe smoke test contract), an **original application icon and embedded manifest/version resource**, and the **beta documentation set** (SDK guide, user guide, architecture, accessibility, threat model, third-party notices, testing, code of conduct, security policy). **The own UI toolkit `ochart-ui` is merged** (issue #22, PR #42: element builder, layout, widgets, four themes with contrast tests, focus/input routing, command palette, overlays, semantics tree, headless interaction and golden tests - see [docs/ui-toolkit.md](docs/ui-toolkit.md)). **The native app shell and end-to-end integration (issue #23) is in progress in a separate PR and is not in this branch's executable yet:** `ochart` on this branch provides the `fetch` CLI and the `spike-a` renderer demo; the Windows UIA provider bridge and app-level crash-log/secret wiring land with the app shell; `cargo xtask test-ui` is still a placeholder; and `cargo xtask package`'s default smoke run awaits the app's `--smoke` mode (`--skip-smoke` verifies build, zip, installer and checksums now). No version has been released yet; tags and releases are owner-gated. README screenshots are deferred until the app shell renders the real UI (tracked with issue #23 / M8 docs).
>
> Requires Rust 1.100.1 with the `x86_64-pc-windows-gnu` host (pinned in `rust-toolchain.toml`) and a GNU toolchain (`gcc`/`ld`/`windres`) on `PATH`. Packaging needs Inno Setup 6 (`ISCC.exe`). OChart is not affiliated with or endorsed by TradingView.

## What works today on this branch

| Area | State |
|---|---|
| SDK beta (`ochart-sdk`, contract v1) | `DataAdapter` and `IndicatorDefinition` contracts merged; worked examples under `examples/` build and pass tests (`cargo test -p example-adapter -p example-indicator`) |
| Data & import (`ochart-core`, `ochart-data`) | Validated bar/series/timeframe types, UTC aggregation, revisioned series cache, CSV/JSON import with row reports and limits, `.ochb` columnar datasets, gap detection and history merge, synthetic demo data |
| Live data (`ochart-net`, `ochart-adapters`) | Own HTTP/1.1 + RFC 6455 WebSocket client over SChannel TLS; keyless wave-1 adapters for Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid and Deribit plus the deterministic `PlaceholderAdapter`; synthetic fixtures; opt-in live smoke tests outside the gate |
| Studies (`ochart-indicators`) | SMA, EMA, VWAP, Bollinger Bands, RSI, MACD, ATR, Stochastic, Volume with incremental/batch runtime, golden reference vectors and deterministic compute swarm |
| Chart engine & replay (`ochart-engine`, `ochart-replay`) | Panes, scales, ticks, series renderers, crosshair, interaction state machine, 8 drawing tools + select, display-list emission, leak-free `ReplayView` and scheduler |
| Storage (`ochart-storage`) | Workspace schema v1, append-only journal, atomic snapshots with backup, crash recovery and quarantine, migrations, export/import, own SHA-256/HMAC |
| Alerts (`ochart-alerts`) | Bar-close price-cross rules (above/below/either, once/every crossing, missed-while-closed), persisted dedupe and log, SSRF-safe webhook validation, HMAC-SHA-256 signed webhooks with bounded retries and redaction |
| Rendering & platform | `ochart-gfx` HAL, `ochart-render` interpreter + CPU reference rasterizer, Direct3D 11 backend with device-lost recovery, `ochart-text` layout + DirectWrite backend, `ochart-platform` contracts + Win32 backend (window/input, DPI v2, clipboard, WIC, DPAPI, notifications, dialogs) |
| Runnable CLI | `ochart fetch` prints chart-ready CSV from the placeholder source; `ochart spike-a` opens the Direct3D 11 100,000-candle renderer demo with mouse zoom/pan, resize, device-loss simulation and `--benchmark` |
| SDK examples | `cargo run -p example-adapter` (CSV-backed adapter over a synthetic fixture, closed bars, complete-bucket aggregation) and `cargo run -p example-indicator` (custom Rate of Change study) |
| Packaging | `cargo xtask package --skip-smoke` builds the release exe (embedded icon/manifest/version 0.1.0-beta.1), a portable zip with README/CHANGELOG/LICENSE/LICENSE-APACHE/THIRD-PARTY-NOTICES, an Inno Setup per-user installer and `SHA256SUMS.txt` in `dist/`; default smoke run awaits the app shell's `--smoke` mode |
| Quality gates | `cargo xtask check` (rustfmt, clippy `-D warnings`, workspace tests, crate boundary check, `cargo deny`, gitleaks), `build`, `fixtures`, `bench`; `test-ui` placeholder; `package`; `verify` = check + build + test-ui + package |
| UI toolkit (`ochart-ui`) | Merged (#42): declarative builder, layout, widgets, themes (dark, light, HC dark/light), focus routing, shortcuts, command palette, overlays, semantics tree, headless goldens - [docs/ui-toolkit.md](docs/ui-toolkit.md) |
| Native app shell & UIA bridge | **Not in this branch yet** (issue #23 in progress): window/update loop, shell composition (top bar, watchlist, chart stack, tool rail, status strip, dialogs), Windows UIA provider bridge, app-level crash log and secret-store wiring, `--smoke` mode; specifications are in `docs/design/`, [docs/user-guide.md](docs/user-guide.md) and [docs/accessibility.md](docs/accessibility.md) |

## Quick start

All commands are PowerShell, run from the repository root. Put `CARGO_HOME` (and `CARGO_TARGET_DIR` if you like) on a drive with room; keep `gcc`, `ld`, `windres`, `cargo-deny` and `gitleaks` on `PATH`.

```powershell
$env:CARGO_HOME = "E:\cargo-home"        # adapt to your machine

# Gates
cargo xtask check                         # fmt, clippy -D warnings, tests, crate boundary, cargo deny, gitleaks
cargo xtask build                         # release build of the workspace (embedded Windows resources)
cargo xtask bench                         # release benchmark harness on deterministic fixtures

# SDK beta examples (issue #27)
cargo test -p example-adapter
cargo test -p example-indicator
cargo run -p example-adapter               # latest 8 closed 1m bars from the embedded CSV fixture
cargo run -p example-adapter -- 5m 4       # latest 4 aggregated 5m bars
cargo run -p example-indicator             # Rate of Change study over 8 synthetic bars

# Existing runnable binary on this branch
cargo run -p ochart -- fetch --symbol BTCUSD --timeframe 1m --bars 5
cargo run --release -p ochart -- spike-a   # Direct3D 11 100k-candle renderer demo (Esc closes)
cargo run --release -p ochart -- spike-a --benchmark

# Packaging (needs Inno Setup 6: ISCC on PATH, ISCC env var, or a standard install folder)
cargo xtask package --skip-smoke           # dist/: portable zip, setup exe, SHA256SUMS.txt
cargo xtask package                        # the same plus packaged-exe smoke run (needs app --smoke mode)
cargo xtask verify                         # check + build + test-ui + package
```

- `ochart fetch` defaults: source `placeholder`, venue `DEMO`, symbol `BTCUSD`, timeframe `1m`, 120 bars, end time `2026-01-01T00:00:00Z`. `--bars 0` prints only the header; the last row of any non-empty request is the provisional forming bar (`state=forming`) and closed history rows are `state=closed`. Output is deterministic synthetic demo data, not market data.
- `ochart spike-a` opens a 1440x900 window with mouse-wheel zoom anchored at the cursor, left-drag pan, resize and Esc/close exit; `--benchmark` defaults to 300 uncapped frames at 1920x1080 with GPU event sync (`--vsync`, `--frames`, `--size`, `--simulate-device-loss-at` are available). Details and the measured M0 results are in [ADR 0002](docs/adr/0002-rendering-and-ui.md).
- `cargo xtask package` writes `dist/ochart-0.1.0-beta.1-windows-x64-portable.zip`, `dist/ochart-0.1.0-beta.1-windows-x64-setup.exe` and `dist/SHA256SUMS.txt`. Generated artifacts are gitignored. The packaged-executable smoke contract is `ochart.exe --smoke --frames 20` -> exit 0 and a stdout line containing `OCHART_SMOKE_OK`; see [docs/testing.md](docs/testing.md).

## Documentation index

| Document | Contents |
|---|---|
| [docs/user-guide.md](docs/user-guide.md) | Install (installer / portable), first run and demo chart, watchlists, timeframes, layouts, studies, drawings, alerts and webhooks, replay, import/export, settings, shortcuts, data locations, troubleshooting (UI specifics pending app merge) |
| [docs/sdk/README.md](docs/sdk/README.md) | SDK beta: `DataAdapter` and `IndicatorDefinition` contracts, descriptors, settings, output rules, contract versions and 0.x compatibility policy, worked examples, how to add an extension |
| [docs/architecture.md](docs/architecture.md) | Crate map and boundaries, layers and rendering pipeline, threading model, data flow, core invariants, security and extension model, xtask gates |
| [docs/security/threat-model.md](docs/security/threat-model.md) | Assets, trust boundaries, controls and residual risks for untrusted CSV/JSON/workspace files, malformed network frames, webhook SSRF, secrets (DPAPI, redaction), local-only logs and crash data, no telemetry, supply chain |
| [docs/accessibility.md](docs/accessibility.md) | Accessibility target, keyboard map, focus model, UIA semantics status, never-color-alone rules, reduced motion, high contrast, DPI/text scaling, verification checklist (honest status: spec complete, app checks pending) |
| [docs/testing.md](docs/testing.md) | Gate and test reference, `cargo xtask package` contract, smoke test marker, manual release checks, known gaps on this branch |
| [docs/third-party-notices.md](docs/third-party-notices.md) | Runtime and build-time dependencies with versions and licenses (`windows` 0.101.0, `serde`/`serde_json`, proc-macro chain incl. the narrow `unicode-ident` exception), bundled IANA tzdata 2026f (public domain), own assets and data |
| [docs/adapters.md](docs/adapters.md), [docs/data-sources.md](docs/data-sources.md) | Wave-1 keyless venue adapters (API, venue matrix, limits, fixtures, live smoke) and the keyless-first source catalogue with terms snapshot |
| [docs/data-format.md](docs/data-format.md), [docs/storage.md](docs/storage.md) | `.ochb` format, CSV/JSON import rules, aggregation/gap/merge; workspace schema v1, journal/snapshot recovery, migrations, export/import, crypto |
| [docs/studies.md](docs/studies.md), [docs/engine.md](docs/engine.md) | Indicator runtime and formulas, golden references, compute swarm, measured performance; chart engine, scales, drawing tools, replay API and benchmarks ([replay section](docs/engine.md#9-replay-ochart-replay)) |
| [docs/alerts.md](docs/alerts.md), [docs/renderer.md](docs/renderer.md), [docs/platform.md](docs/platform.md), [docs/benchmarks.md](docs/benchmarks.md) | Alert rules/state machine, webhook signing and SSRF validation, delivery log; renderer/CPU rasterizer/D3D11 backend; platform/text services; benchmark baseline |
| [docs/ui-toolkit.md](docs/ui-toolkit.md), [docs/design/README.md](docs/design/README.md) | Implemented UI toolkit (API, semantics tree, themes, headless goldens, M3 deviations) and the design direction: tokens, wireframes, accessibility spec (acceptance reference for the app shell) |
| [docs/adr/](docs/adr/0001-architecture.md) | ADR 0001 architecture/boundaries/allowlist, ADR 0002 rendering/UI spikes (with net annex), ADR 0003 license split, ADR 0004 keyless data sources |
| [CONTRIBUTING.md](CONTRIBUTING.md), [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md), [SECURITY.md](SECURITY.md), [CHANGELOG.md](CHANGELOG.md) | Issue -> branch -> PR -> review workflow and DCO, community standards, vulnerability reporting and local-data policy, change history |

## Repository layout

| Path | Purpose |
|---|---|
| `crates/ochart-core` (Apache-2.0) | Time, timeframe, bar and series types and invariants, civil time + bundled tzdata, formatting |
| `crates/ochart-sdk` (Apache-2.0) | Public extension contracts: `DataAdapter`, `IndicatorDefinition`, descriptors, settings, outputs |
| `crates/ochart-net` (AGPL-3.0-only) | Own HTTP/1.1 and RFC 6455 WebSocket clients over SChannel TLS, retry/backoff and rate limiting |
| `crates/ochart-data` (Apache-2.0) | Normalization, aggregation, series cache, CSV/JSON import, `.ochb` files, gap recovery, demo data |
| `crates/ochart-adapters` (AGPL-3.0-only) | Deterministic `PlaceholderAdapter` and wave-1 keyless venue adapters with synthetic fixtures |
| `crates/ochart-indicators` (Apache-2.0) | Nine built-in studies, incremental runtime, golden vectors and compute swarm |
| `crates/ochart-engine`, `ochart-replay` (Apache-2.0 / AGPL-3.0-only) | Chart model, interaction, drawings, display lists; leak-free replay view and scheduler |
| `crates/ochart-gfx`, `ochart-render` (Apache-2.0), `ochart-gfx-d3d11` (AGPL-3.0-only) | GPU HAL, display-list interpreter + CPU rasterizer/PNG encoder, Direct3D 11 backend |
| `crates/ochart-text`, `ochart-text-directwrite` (Apache-2.0 / AGPL-3.0-only) | Text contracts + layout; DirectWrite backend |
| `crates/ochart-platform`, `ochart-platform-windows` (Apache-2.0 / AGPL-3.0-only) | OS service contracts; Win32 implementation (window/input, DPI v2, clipboard, WIC, DPAPI, notifications, dialogs) |
| `crates/ochart-ui` (Apache-2.0) | Own UI toolkit (merged #42): builder, layout, widgets, themes/tokens, routing, focus, command palette, overlays, semantics tree, display-list output, headless goldens; used by the app shell (issue #23) |
| `crates/ochart-storage`, `ochart-alerts` (AGPL-3.0-only) | Workspace persistence/recovery/crypto; alert engine, dedupe, signed webhooks |
| `examples/example-adapter`, `examples/example-indicator` (Apache-2.0) | SDK beta worked examples (workspace members; tests and runnable demos) |
| `packaging/` | Original application icon (`ochart.ico`), application manifest (`ochart.manifest`), Inno Setup script (`ochart.iss`), packaging notes |
| `apps/ochart` (AGPL-3.0-only) | Composition root: `ochart fetch` CLI, `ochart spike-a` demo, `build.rs` embedding icon/manifest/version resource; the native desktop app shell lands with issue #23 |
| `xtask` (AGPL-3.0-only) | Repository automation: `check`, `build`, `test-ui`, `fixtures`, `bench`, `package`, `verify` |
| `docs/`, `fixtures/`, `bench/`, `scripts/` | Documentation and ADRs; deterministic synthetic fixtures; benchmark harness; indicator golden vectors and independent Python reference |
| `.github/` | Windows CI workflow, issue/PR templates, CODEOWNERS |

## Planned in v1 (app shell integration in progress)

| Area | What it does |
|---|---|
| Native Windows app | Windows 10 (22H2) and Windows 11 x64 desktop application; per-user installer and portable zip; single small executable; dark/light + high-contrast themes; per-monitor DPI; keyboard-first with UI Automation for core controls |
| Charting core | Candles, line, area and OHLC bars, volume, linear/log price scale, crosshair, multi-pane with draggable splitters, PNG export |
| Local-first workspace | Watchlists, saved layouts, studies, drawings and alerts in versioned local files with crash-safe journal, recovery and forward migrations; CSV/JSON import; synthetic demo data; no account or server required |
| Live data | Keyless public feeds with no key or account: Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid and Deribit; deterministic UTC timeframe aggregation; gap detection and refetch; visible live/reconnecting/stale/delayed/offline states. Polymarket, Kalshi and wave-2 venues are tracked fast-follows; keyless data is for private local use, not redistribution |
| Studies | The nine built-in indicators on a parallel incremental runtime with golden parity tests, plus compile-in custom studies via the SDK |
| Drawings | Trendline, ray, horizontal/vertical line, rectangle, Fibonacci retracement, text and measure; magnet mode; undo/redo; data-space anchors |
| Alerts | Price-cross alerts on bar close; native Windows notifications and sound; signed HMAC-SHA-256 webhooks with retries and a redacted delivery log; dedupe persisted across restarts |
| Replay, layouts and exports | Leak-free bar replay with play/pause/step/speeds; 1/2/4 chart layouts; crosshair sync; PNG, CSV and workspace export |
| Extensibility and packaging | Rust SDK beta for data adapters and indicator definitions (compile-in extensions); Inno Setup installer + portable zip + SHA-256; `v0.1.0-beta.1` GitHub prerelease once gates pass and the owner approves publication |

## Technology (from scratch, Rust)

- **Language:** Rust edition 2024, Cargo workspace (`crates/ochart-*`, `examples/*`, `apps/ochart`, `xtask`), pinned toolchain 1.100.1 (`x86_64-pc-windows-gnu`).
- **Platform:** Win32/WinRT through the official `windows` crate, isolated in `ochart-platform-windows` (plus the D3D11, DirectWrite and SChannel backend crates).
- **Rendering:** own 2D GPU renderer on Direct3D 11 + DXGI with own HLSL shaders behind `ochart-gfx`; own CPU reference rasterizer for deterministic tests.
- **Text:** DirectWrite glyph rasterization behind `ochart-text`; own layout, caret, hit-testing and caching logic.
- **UI:** own UI toolkit in `ochart-ui` (merged, headless-tested) - no third-party UI framework.
- **Chart engine:** own engine (scales, axes, panes, series, crosshair, drawing geometry, replay view, display lists).
- **Data and storage:** own HTTP/1.1 + WebSocket clients over SChannel, venue adapters, normalization, aggregation, gap recovery, CSV/JSON import, columnar `.ochb` cache, versioned workspace files with journal. No database and no server.
- **Foundation crates only:** `windows` 0.101.0, `serde`/`serde_json`, Windows SChannel TLS, own SHA-256/HMAC. No charting, UI, windowing, async-runtime or webview libraries. See [docs/third-party-notices.md](docs/third-party-notices.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Every change starts as a GitHub Issue, lands through a Pull Request from a topic branch/worktree, needs an independent review approval and green required checks, and merges with squash merge into protected `main`. All commits need DCO sign-off (`git commit -s`); there is no CLA. By participating you agree to the [Code of Conduct](CODE_OF_CONDUCT.md).

## Security

See [SECURITY.md](SECURITY.md) and [docs/security/threat-model.md](docs/security/threat-model.md). OChart is local-first: no telemetry, no automatic uploads, local-only crash data. Report vulnerabilities privately through GitHub security advisories.

## License

- The application as a whole and non-reusable crates: `AGPL-3.0-only` (see [LICENSE](LICENSE)).
- Reusable crates listed in [docs/adr/0003-license.md](docs/adr/0003-license.md) and the SDK examples: `Apache-2.0` (see [LICENSE-APACHE](LICENSE-APACHE)).
- Third-party components and bundled timezone data: [docs/third-party-notices.md](docs/third-party-notices.md).
- Contributions require DCO sign-off; no CLA.

OChart is not affiliated with or endorsed by TradingView.
