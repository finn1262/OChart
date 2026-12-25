# OChart

**Open-source, native, local-first charting workstation for Windows** - fast candlestick charts, indicators, drawings, alerts and leak-free bar replay, built from scratch in Rust. No browser, no WebView, no Electron, no account, no server, no lock-in.

> **Status (2026-12-26, development branch for `v0.1.0-beta.1`):** the core is merged and tested at crate level - M0 foundations, and the M1-M7 product crates: networking (`ochart-net`), data engine (`ochart-data`), seven wave-1 keyless venue adapters (`ochart-adapters`), nine built-in studies and the indicator runtime (`ochart-indicators`), storage (`ochart-storage`), chart engine and replay (`ochart-engine`, `ochart-replay`), bar-close alerts and signed webhooks (`ochart-alerts`), renderer/CPU rasterizer/Direct3D 11 backend (`ochart-render`, `ochart-gfx`, `ochart-gfx-d3d11`), and platform/text foundations (`ochart-platform`, `ochart-text`, `ochart-platform-windows`, `ochart-text-directwrite`). This branch (issue #27) adds the M8 deliverables that do not depend on the UI shell: **SDK beta examples** (`examples/example-adapter`, `examples/example-indicator`), **release packaging** (`cargo xtask package`: portable zip, Inno Setup per-user installer, SHA-256 sums, packaged-exe smoke test contract), an **original application icon and embedded manifest/version resource**, and the **beta documentation set** (SDK guide, user guide, architecture, accessibility, threat model, third-party notices, testing, code of conduct, security policy). **The own UI toolkit `ochart-ui` is merged** (issue #22, PR #42: element builder, layout, widgets, four themes with contrast tests, focus/input routing, command palette, overlays, semantics tree, headless interaction and golden tests - see [docs/ui-toolkit.md](docs/ui-toolkit.md)). **The native app shell Phase A is merged** (issue #23 part 1, PR #44): `ochart` with no arguments opens the real Windows window (Win32 + Direct3D 11) against `%LOCALAPPDATA%\OChart` with a demo workspace (`DEMO:BTCUSD 1m`, 20,000 deterministic synthetic bars), watchlist, 1/2/4-pane layouts, timeframes, session drawing tools, Settings, command palette, Import dialog (CSV/JSON to `.ochb` dataset on a background worker), autosave + crash recovery, dark/light/high-contrast themes and display timezones; `ochart --smoke` opens the real window and prints `OCHART_SMOKE_OK ...`; `ochart --version` prints `OChart 0.1.0-beta.1`. Headless interaction tests and nine CPU goldens are committed under `apps/ochart/tests/`. **Phase B (issue #23 part 2) is still pending:** studies UI, full drawing editing/persistence, alert delivery UI and webhook wiring (including the app-side DPAPI-backed `SecretStore`), replay UI, live venue feeds, imported datasets on charts (column mapping/preview), PNG/CSV/workspace exports and workspace import, the Windows UI Automation provider, keyboard chart crosshair navigation, the in-app shortcuts screen and the local crash-log writer. This branch (issue #27) adds the M8 deliverables: **SDK beta examples** (`examples/example-adapter`, `examples/example-indicator`), **release packaging** (`cargo xtask package`: portable zip, Inno Setup per-user installer, SHA-256 sums, packaged-executable smoke test), an **original application icon and embedded manifest/version resource**, and the **beta documentation set** (SDK guide, user guide, shortcuts, architecture, accessibility, threat model, third-party notices, testing, code of conduct, security policy). `cargo xtask test-ui` is still a placeholder (the `ochart-ui` and `ochart` headless/golden suites run under `cargo test`). No version has been released yet; tags and releases are owner-gated. README screenshots are deferred until Phase B completes the app surface (tracked with #23).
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
| Native app shell - Phase A (#44) | `ochart` opens the Windows app: demo workspace and chart, virtualized watchlist, 1/2/4-pane layouts, timeframes, session drawing tools (9 tools, magnet, hide/lock), Settings, command palette, Import dialog (CSV/JSON -> `.ochb` dataset), autosave/journal/recovery with visible banner, themes, timezone switching, About/diagnostics, nine CPU goldens + headless flows; [docs/user-guide.md](docs/user-guide.md), [docs/shortcuts.md](docs/shortcuts.md) |
| Runnable binary | `ochart` (GUI), `ochart --smoke [--frames N] [--screenshot <png>] [--size WxH]`, `ochart --version`, `ochart --help`; `ochart fetch` prints chart-ready CSV from the placeholder source; `ochart spike-a` opens the Direct3D 11 100,000-candle renderer demo with mouse zoom/pan, resize, device-loss simulation and `--benchmark` |
| SDK examples | `cargo run -p example-adapter` (CSV-backed adapter over a synthetic fixture, closed bars, complete-bucket aggregation) and `cargo run -p example-indicator` (custom Rate of Change study) |
| Packaging | `cargo xtask package` builds the release exe (embedded icon/manifest/version 0.1.0-beta.1, `panic = "abort"`), a portable zip with README/CHANGELOG/LICENSE/LICENSE-APACHE/THIRD-PARTY-NOTICES, an Inno Setup per-user installer and `SHA256SUMS.txt` in `dist/`, then runs the packaged-exe smoke test (`ochart.exe --smoke --frames 20`, marker `OCHART_SMOKE_OK`); `--skip-smoke` skips only the smoke run; missing `windres` fails packaging |
| Quality gates | `cargo xtask check` (rustfmt, clippy `-D warnings`, workspace tests incl. app headless/golden suites, crate boundary check, `cargo deny`, gitleaks), `build`, `fixtures`, `bench`; `test-ui` (headless renderer/UI/engine/app suites; `OCHART_GPU_TESTS=1` adds GPU smoke); `package` (portable zip + installer + SHA-256 + GPU smoke run); `verify` = check + build + test-ui + package |
| UI toolkit (`ochart-ui`) | Merged (#42): declarative builder, layout, widgets, themes (dark, light, HC dark/light), focus routing, shortcuts, command palette, overlays, semantics tree, headless goldens - [docs/ui-toolkit.md](docs/ui-toolkit.md) |
| Phase B app integration (pending, #23) | Studies UI, full drawing editing/persistence, alerts/webhook delivery UI (app-side DPAPI `SecretStore`, settings UI), replay UI, live venue feeds, imported datasets on charts (column mapping/preview/unit override/progress), PNG/CSV/workspace exports + workspace import, Windows UI Automation provider bridge, keyboard chart crosshair navigation, in-app shortcuts screen, app-level local crash-log writer/redaction; tracked in [docs/user-guide.md](docs/user-guide.md) section 18 and [docs/testing.md](docs/testing.md) |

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

# App (Phase A shell; release build recommended)
cargo run --release -p ochart               # opens the native window against %LOCALAPPDATA%\OChart
cargo run --release -p ochart -- --smoke --frames 20   # GPU smoke: prints OCHART_SMOKE_OK ... and exits 0
cargo run -p ochart -- --version            # prints OChart 0.1.0-beta.1
cargo test -p ochart --locked               # app unit, headless flow, golden and build_support tests
cargo test -p ochart --test goldens         # CPU golden snapshots (OCHART_BLESS_GOLDENS=1 to regenerate intentionally)
cargo run -p ochart -- fetch --symbol BTCUSD --timeframe 1m --bars 5
cargo run --release -p ochart -- spike-a   # Direct3D 11 100k-candle renderer demo (Esc closes)
cargo run --release -p ochart -- spike-a --benchmark

# Packaging (needs Inno Setup 6: ISCC on PATH, ISCC env var, or a standard install folder; windres for resources)
cargo xtask package                        # dist/: portable zip, setup exe, SHA256SUMS.txt + GPU smoke run
cargo xtask package --skip-smoke           # the same without the smoke run
cargo xtask verify                         # check + build + test-ui + package
```

- `ochart` (no arguments) opens the Phase A desktop shell on the demo workspace (offline, deterministic synthetic data); keyboard shortcuts are in [docs/shortcuts.md](docs/shortcuts.md) and the full walkthrough in [docs/user-guide.md](docs/user-guide.md). `ochart --smoke` opens the real window, waits for demo data, renders the frames, prints `OCHART_SMOKE_OK frames=N size=WxH bars=... text=... elapsed_ms=...` and exits 0.
- `ochart fetch` defaults: source `placeholder`, venue `DEMO`, symbol `BTCUSD`, timeframe `1m`, 120 bars, end time `2026-01-01T00:00:00Z`. `--bars 0` prints only the header; the last row of any non-empty request is the provisional forming bar (`state=forming`) and closed history rows are `state=closed`. Output is deterministic synthetic demo data, not market data.
- `ochart spike-a` opens a 1440x900 window with mouse-wheel zoom anchored at the cursor, left-drag pan, resize and Esc/close exit; `--benchmark` defaults to 300 uncapped frames at 1920x1080 with GPU event sync (`--vsync`, `--frames`, `--size`, `--simulate-device-loss-at` are available). Details and the measured M0 results are in [ADR 0002](docs/adr/0002-rendering-and-ui.md).
- `cargo xtask package` writes `dist/ochart-0.1.0-beta.1-windows-x64-portable.zip`, `dist/ochart-0.1.0-beta.1-windows-x64-setup.exe` and `dist/SHA256SUMS.txt`. Generated artifacts are gitignored. The packaged-executable smoke contract is `ochart.exe --smoke --frames 20` -> exit 0 and a stdout line containing `OCHART_SMOKE_OK`; see [docs/testing.md](docs/testing.md).

## Documentation index

| Document | Contents |
|---|---|
| [docs/user-guide.md](docs/user-guide.md) | Install (installer / portable), launching, Phase A demo workspace and shell tour, watchlists, timeframes, layouts, session drawings, Import dialog, Settings, persistence/recovery, data locations, troubleshooting, and what is pending Phase B (studies UI, drawing persistence, alerts/webhooks, replay, live feeds, exports) |
| [docs/shortcuts.md](docs/shortcuts.md) | Implemented Phase A keyboard shortcut reference (command registry, layouts, palette, text/numeric fields, charts, watchlist, dialogs, Tab order, keys reserved for Phase B) |
| [docs/sdk/README.md](docs/sdk/README.md) | SDK beta: `DataAdapter` and `IndicatorDefinition` contracts, descriptors, settings, output rules, contract versions and 0.x compatibility policy, worked examples, how to add an extension |
| [docs/architecture.md](docs/architecture.md) | Crate map and boundaries, layers and rendering pipeline, threading model, data flow, core invariants, security and extension model, xtask gates |
| [docs/security/threat-model.md](docs/security/threat-model.md) | Assets, trust boundaries, controls and residual risks for untrusted CSV/JSON/workspace files, malformed network frames, webhook SSRF, secrets (DPAPI, redaction), local-only logs and crash data, no telemetry, supply chain |
| [docs/accessibility.md](docs/accessibility.md) | Accessibility target, implemented Phase A shortcuts vs Phase B target map, focus model, semantics tree/UIA status, never-color-alone rules, reduced motion, high contrast, DPI/text scaling, verification checklist (honest status: toolkit + Phase A headless coverage merged, UIA bridge + full manual pass pending) |
| [docs/testing.md](docs/testing.md) | Gate and test reference (crates, SDK examples, app headless/golden tests, GPU smoke), `cargo xtask package` contract, smoke marker, manual release checks, pending Phase B gaps |
| [docs/third-party-notices.md](docs/third-party-notices.md) | Runtime and build-time dependencies with versions and licenses (`windows` 0.101.0, `serde`/`serde_json`, proc-macro chain incl. the narrow `unicode-ident` exception), bundled IANA tzdata 2026f (public domain), own assets and data |
| [docs/adapters.md](docs/adapters.md), [docs/data-sources.md](docs/data-sources.md) | Wave-1 keyless venue adapters (API, venue matrix, limits, fixtures, live smoke) and the keyless-first source catalogue with terms snapshot |
| [docs/data-format.md](docs/data-format.md), [docs/storage.md](docs/storage.md) | `.ochb` format, CSV/JSON import rules, aggregation/gap/merge; workspace schema v1, journal/snapshot recovery, migrations, export/import, crypto |
| [docs/studies.md](docs/studies.md), [docs/engine.md](docs/engine.md) | Indicator runtime and formulas, golden references, compute swarm, measured performance; chart engine, scales, drawing tools, replay API and benchmarks ([replay section](docs/engine.md#9-replay-ochart-replay)) |
| [docs/alerts.md](docs/alerts.md), [docs/renderer.md](docs/renderer.md), [docs/platform.md](docs/platform.md), [docs/benchmarks.md](docs/benchmarks.md) | Alert rules/state machine, webhook signing and SSRF validation, delivery log; renderer/CPU rasterizer/D3D11 backend; platform/text services; benchmark baseline |
| [docs/ui-toolkit.md](docs/ui-toolkit.md), [docs/design/README.md](docs/design/README.md) | Implemented UI toolkit (API, semantics tree, themes, headless goldens, M3 deviations) and the design direction: tokens, wireframes, accessibility spec (Phase B reference where Phase A differs) |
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
| `crates/ochart-ui` (Apache-2.0) | Own UI toolkit (#42): builder, layout, widgets, themes/tokens, routing, focus, command palette, overlays, semantics tree, display-list output, headless goldens; used by the Phase A app shell |
| `crates/ochart-storage`, `ochart-alerts` (AGPL-3.0-only) | Workspace persistence/recovery/crypto; alert engine, dedupe, signed webhooks |
| `examples/example-adapter`, `examples/example-indicator` (Apache-2.0) | SDK beta worked examples (workspace members; tests and runnable demos) |
| `packaging/` | Original application icon (`ochart.ico`), application manifest (`ochart.manifest`), Inno Setup script (`ochart.iss`), packaging notes |
| `apps/ochart` (AGPL-3.0-only) | Composition root: **Phase A native app shell** (`app`, `ui_shell`, `gfx_loop`, `feed` worker, `commands`, `state`, `prefs`, `dialogs`, `probe`, headless/golden tests, `--smoke`), `ochart fetch` CLI, `ochart spike-a` demo, `build.rs` + `build_support.rs` embedding icon/manifest/version resource |
| `xtask` (AGPL-3.0-only) | Repository automation: `check`, `build`, `test-ui`, `fixtures`, `bench`, `package`, `verify` |
| `docs/`, `fixtures/`, `bench/`, `scripts/` | Documentation and ADRs (incl. `docs/user-guide.md`, `docs/shortcuts.md`, `docs/sdk/`, `docs/security/`); deterministic synthetic fixtures; benchmark harness; indicator golden vectors and independent Python reference |
| `.github/` | Windows CI workflow, issue/PR templates, CODEOWNERS |

## Planned for Phase B and the rest of v1

Phase A already ships the native window, demo workspace/chart, watchlist, 1/2/4 layouts, session drawings, Settings, command palette, Import dialog, autosave/recovery and GPU smoke (see "What works today"). Still planned:

| Area | What it does |
|---|---|
| Phase B app integration | Studies UI (add/edit/own-pane plots/legend), full drawing editing and persistence, alerts/webhooks UI + delivery + DPAPI `SecretStore`, replay UI, live keyless venue feeds, imported datasets on charts, PNG/CSV/workspace exports + workspace import, Windows UI Automation provider, keyboard chart crosshair navigation, in-app shortcuts screen, local-only crash log |
| Charting core | Phase A has candles, volume lane, grid, axes, crosshair, last-price tag, zoom/pan, 1/2/4 panes; additional series types (line/area/OHLC), log scale UI and PNG export follow |
| Local-first workspace | Phase A persists theme/timezone/watchlist/layouts/panes/prefs with journal, snapshots and recovery and imports CSV/JSON to `.ochb` datasets; Phase B adds saved custom layouts, persisted studies and drawings, and dataset-to-chart wiring |
| Live data | Keyless public feeds with no key or account: Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid and Deribit; deterministic UTC timeframe aggregation; gap detection and refetch; visible live/reconnecting/stale/delayed/offline states. Polymarket, Kalshi and wave-2 venues are tracked fast-follows; keyless data is for private local use, not redistribution |
| Studies | The nine built-in indicators on a parallel incremental runtime with golden parity tests, plus compile-in custom studies via the SDK |
| Drawings | Phase A: 8 tools + select, magnet, hide/lock, delete (session-only); Phase B: workspace persistence (data-space anchors), move/resize, copy/paste, text entry, style/z-order, undo/redo |
| Alerts | Engine merged (`ochart-alerts`): bar-close price crosses, dedupe, SSRF-safe signed webhooks, redacted log; Phase B wires rule UI, evaluation, notifications and the DPAPI-backed `SecretStore` |
| Replay and exports | Replay core merged (`ochart-replay`: leak-free view + scheduler); Phase B adds replay UI/transport; PNG/CSV/workspace export and workspace import follow |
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

See [SECURITY.md](SECURITY.md) and [docs/security/threat-model.md](docs/security/threat-model.md). OChart is local-first: no telemetry, no automatic uploads, crash logs/minidumps local-only by policy (the writer, app-side DPAPI `SecretStore` and live network wiring land with Phase B, #23). Report vulnerabilities privately through GitHub security advisories.

## License

- The application as a whole and non-reusable crates: `AGPL-3.0-only` (see [LICENSE](LICENSE)).
- Reusable crates listed in [docs/adr/0003-license.md](docs/adr/0003-license.md) and the SDK examples: `Apache-2.0` (see [LICENSE-APACHE](LICENSE-APACHE)).
- Third-party components and bundled timezone data: [docs/third-party-notices.md](docs/third-party-notices.md).
- Contributions require DCO sign-off; no CLA.

OChart is not affiliated with or endorsed by TradingView.
