# Changelog

All notable changes to OChart are documented in this file. The format follows Keep a Changelog and the project uses semantic versioning once releases begin.

## [Unreleased]

Changes after `0.1.0-beta.1` will be listed here. Nothing is planned for a release until the native app shell (issue #23) merges and the owner approves the beta publication.

## [0.1.0-beta.1] - 2026-12-26 (development version)

> **Release status:** the workspace version is `0.1.0-beta.1`, but **no git tag or GitHub release has been published yet**. The beta release (installer + portable zip + SHA-256) is owner-gated and requires the native app shell PR (issue #23), the full `cargo xtask verify` (including the packaged-executable smoke run), the M8 accessibility/security passes and the release checklist. On this development branch the app shell is not in the executable yet; see the notes at the end of this section.

### Added

**Foundations and tooling (M0)**

- Cargo workspace with all planned `crates/ochart-*`, `apps/ochart`, `xtask`, pinned Rust 1.100.1 toolchain (`x86_64-pc-windows-gnu`), formatting and lint configuration (`missing_docs`, `rust_2018_idioms`).
- `cargo xtask` automation: `check` (rustfmt, clippy `-D warnings`, locked workspace tests, `cargo metadata` + source-scan crate boundary check, `cargo deny`, gitleaks), `build`, `fixtures`, `bench`, `package` (see M8 below), `test-ui`, `verify` = check + build + test-ui + package.
- SBOM-friendly dependency policy: `deny.toml` license allowlist (MIT, Apache-2.0, BSD, ISC, MPL-2.0), advisory/yanked checks, bans and registry pinning; `Cargo.lock` committed; `.gitleaks.toml`; CI workflow on Windows (`cargo xtask check` + `cargo xtask build`), issue/PR templates and CODEOWNERS.
- Deterministic synthetic fixture generator (`cargo xtask fixtures`, committed 1k fixtures, gitignored 10k/100k/1M) and release benchmark harness (`cargo xtask bench`, `bench/out/report.md` / `.json`).
- M0 spike A: Direct3D 11 100k-candle renderer (`ochart spike-a`, `--benchmark`, `--simulate-device-loss-at`) with runtime HLSL compile, DirectWrite labels, zoom/pan/resize (ADR 0002).
- M0 spike B/C evidence and UI design drafts: design tokens, shell wireframes, accessibility notes under `docs/design/`.
- Placeholder information fetcher: `ochart-core` time/timeframe/bar/series types, `ochart-sdk` `DataAdapter` contract, `ochart-data` normalization, `PlaceholderAdapter` and `ochart fetch` CSV output.
- Keyless-first public data policy: ADR 0004 and `docs/data-sources.md` catalogue (snapshot 2026-12-25).

**Core product crates (M1-M7)**

- `ochart-net` (AGPL-3.0-only): own HTTP/1.1 and RFC 6455 WebSocket clients over Windows SChannel TLS, retries/backoff, rate limiter, cancellation tokens, URL parsing; local mock-server tests; opt-in live smoke tests.
- `ochart-data` (Apache-2.0): normalization, deterministic UTC timeframe aggregation, revisioned series cache, CSV/JSON import with column aliases/timestamp units/duplicate policies/row reports/size and row caps/cancellation, `.ochb` columnar format with CRC and atomic dataset files, gap detection, history merge, deterministic demo data.
- `ochart-adapters` (AGPL-3.0-only): wave-1 keyless venue adapters for Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid and Deribit (REST history + WebSocket live where available, derived timeframes, documented limits and rate-limit metadata, synthetic provider-shaped fixtures) plus the `PlaceholderAdapter`.
- `ochart-indicators` (Apache-2.0): nine built-in studies - SMA, EMA, VWAP, Bollinger Bands, RSI (Wilder), MACD, ATR (Wilder), Stochastic (slow), Volume - on an incremental/batch runtime (LRU cache, bounded queue, supersession, cancellation, snapshot-based forming previews), independent Python reference and golden vectors, property tests, deterministic compute swarm.
- `ochart-gfx` / `ochart-render` (Apache-2.0) and `ochart-gfx-d3d11` (AGPL-3.0-only): GPU HAL contracts, display-list interpreter with batching/tessellation/texture cache, CPU reference rasterizer and own PNG encoder for deterministic goldens, Direct3D 11 2D backend with device-lost recovery.
- `ochart-text` (Apache-2.0), `ochart-text-directwrite`, `ochart-platform` (Apache-2.0), `ochart-platform-windows` (AGPL-3.0-only): text metrics/metrics/layout/caret geometry and deterministic bitmap rasterizer, DirectWrite backend, OS service contracts, Win32 backend (window/input pump, per-monitor DPI v2, clipboard, WIC PNG/BMP codec, DPAPI `protect_secret`/`unprotect_secret`, shell/WinRT notifications, file dialogs, `%LOCALAPPDATA%\OChart`).
- `ochart-storage` (AGPL-3.0-only): workspace schema v1 with strict validation and caps, append-only JSONL journal, atomic snapshots with backup rotation, crash recovery and quarantine of corrupt files, forward migration framework, workspace export/import (Replace/Merge), own SHA-256/HMAC-SHA-256 with FIPS/RFC test vectors.
- `ochart-engine` (Apache-2.0) and `ochart-replay` (AGPL-3.0-only): chart model, panes, price/time scales, ticks, series renderers, crosshair, interaction state machine, drawing tools (trendline, ray, horizontal/vertical line, rectangle, Fibonacci retracement, text, measure) with data-space anchors and hit testing, display-list emission; civil time with ten bundled IANA tzdata 2026f zones; leak-free `ReplayView`, scheduler and speeds.
- `ochart-alerts` (AGPL-3.0-only): bar-close price-cross rules (above/below/either; once/every crossing; missed-while-closed policy), persisted dedupe and bounded log, SSRF-safe webhook URL validation (resolve-then-check over blocked ranges, explicit local-endpoint opt-in, redirects refused), HMAC-SHA-256 signed webhook delivery (`X-OChart-Timestamp`, `X-OChart-Signature`) with timeouts, bounded retries, one request per attempt and redacted delivery details.
- `ochart-ui` (Apache-2.0, issue #22): own UI toolkit - declarative element builder, eager logical layout, widgets, four themes mirroring the design tokens with WCAG contrast unit tests, pointer/keyboard/focus routing, shortcuts, command palette, modal dialogs, menus/dropdowns/tooltips/toasts, virtual lists, semantics tree, display-list output, headless interaction/overlay/golden tests ([`docs/ui-toolkit.md`](docs/ui-toolkit.md)).

**SDK beta, packaging and documentation (M8, issue #27)**

- SDK beta examples as workspace members (Apache-2.0): `examples/example-adapter` (CSV-backed `DataAdapter` over an embedded synthetic 120-bar fixture with strict parsing, closed-bar emission, end-time cutoffs and complete-bucket UTC aggregation; 8 tests and a runnable demo) and `examples/example-indicator` (custom `IndicatorDefinition` Rate of Change study with typed inputs, warmup, zero-base handling in percent mode plus absolute point change from a zero base, output validation and no-look-ahead tests; 9 tests and a runnable demo). Crate boundary rules and source-directory resolution updated for `examples/`.
- Release packaging (`cargo xtask package [--skip-smoke]`): builds the release `ochart.exe`, stages the portable folder, writes `dist/ochart-<version>-windows-x64-portable.zip` (own standard-library ZIP writer with CRC-32 and fixed timestamps; exe + README + CHANGELOG + LICENSE + LICENSE-APACHE + THIRD-PARTY-NOTICES; 30 MiB budget check), compiles the Inno Setup 6 script `packaging/ochart.iss` to `dist/ochart-<version>-windows-x64-setup.exe` (per-user install to `%LOCALAPPDATA%\Programs\OChart`, no admin, Start Menu shortcut, optional desktop icon, uninstaller that asks before deleting user data and never deletes it silently), writes `dist/SHA256SUMS.txt` (own SHA-256 with FIPS vectors) and runs the packaged-executable smoke test (`ochart.exe --smoke --frames 20`, exit 0 + stdout marker `OCHART_SMOKE_OK`; `--skip-smoke` skips only the smoke run).
- Original OChart application icon `packaging/ochart.ico` (own design: three ascending candles on a dark rounded tile; 16, 24, 32, 48, 64, 128 and 256 px) and application manifest `packaging/ochart.manifest` (per-monitor DPI v2, Windows 10/11 compatibility, `asInvoker`, long path aware, UTF-8 active code page, Common Controls v6).
- `apps/ochart/build.rs` (no build dependencies; pure helpers in `apps/ochart/build_support.rs` with integration tests in `apps/ochart/tests/build_support.rs` run by `cargo test -p ochart`): compiles icon, manifest and a VERSIONINFO resource with `windres` and links them into `ochart.exe`; writes a gcc `-specs=` override that omits MinGW's `default-manifest.o` so exactly one RT_MANIFEST resource is embedded; declares `cargo:rerun-if-env-changed` for `WINDRES`, `PATH` and `OCHART_REQUIRE_RESOURCES` so changing the resource compiler rebuilds; skips resource embedding with a cargo warning in a plain `cargo build` when `windres` is unavailable or the target is not Windows GNU. `cargo xtask package` builds with `OCHART_REQUIRE_RESOURCES=1` so packaging fails rather than shipping a resource-less executable.
- Workspace version bumped to `0.1.0-beta.1`; version resource fields follow the package version (`0.1.0.0` numeric quad, `0.1.0-beta.1` string).
- Documentation set: [`docs/sdk/README.md`](docs/sdk/README.md) (SDK contracts, versioning and 0.x compatibility, examples, extension checklist), [`docs/user-guide.md`](docs/user-guide.md) (install/portable, demo, watchlists, timeframes, layouts, studies, drawings, alerts/webhooks, replay, import/export, settings, shortcuts, data locations), [`docs/architecture.md`](docs/architecture.md) (crate map, rendering pipeline, threads, data flow, invariants), [`docs/accessibility.md`](docs/accessibility.md) (keyboard map, focus, UIA status, reduced motion, high contrast, verification checklist), [`docs/security/threat-model.md`](docs/security/threat-model.md) (untrusted files, network frames, webhook SSRF, secrets/DPAPI/redaction, local-only logs and crash data, no telemetry, supply chain), [`docs/third-party-notices.md`](docs/third-party-notices.md), [`docs/testing.md`](docs/testing.md), [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) (Contributor Covenant 2.1) and `packaging/README.md`.
- Refreshed [`README.md`](README.md) (what works today, exact PowerShell build/run/test commands, docs index, licenses), [`SECURITY.md`](SECURITY.md) (local crash-log and secret-handling policy, pre-release support status) and this changelog.

### Changed

- Workspace version `0.0.0` -> `0.1.0-beta.1` across all workspace packages and `Cargo.lock`; two example crates added to the workspace.
- `[profile.release]` now sets `panic = "abort"` alongside `lto = "thin"`, `codegen-units = 1` and `strip = "symbols"` (plan M8 release profile); tests and the standalone bench harness keep unwinding.
- `cargo xtask package` replaces the M0 placeholder; `cargo xtask verify` now runs `check + build + test-ui + package`; xtask help text updated.
- `xtask/src/boundary.rs`: boundary rules for `example-adapter` and `example-indicator` (internal deps `ochart-core`, `ochart-sdk`; no foundation crates) and source scan for `examples/*/src`.
- `deny.toml`: `unicode-ident` build-time exception documented in [docs/third-party-notices.md](docs/third-party-notices.md) and ADR 0001 (from the serde derive chain; not linked into `ochart.exe`).
- Repository hygiene: `dist/` (generated packaging artifacts) was already gitignored and stays untracked; `test-ui` remains a placeholder on this branch.

### Known limitations on this branch (resolved by the app shell PR, issue #23)

- The native app shell / composition root is not in the executable yet: `ochart` provides `fetch`, `spike-a` and `--help`; the shell window/update loop, app-level wiring (secret store, crash log, layout/screens, dialogs), UIA provider bridge and `--smoke` mode land with the app shell PR.
- `ochart.exe --smoke --frames 20` is rejected by the current CLI, so the default `cargo xtask package` / `cargo xtask verify` fail at the smoke step with an explanatory error; `cargo xtask package --skip-smoke` verifies the release build, portable zip, installer and checksums now.
- `cargo xtask test-ui` is still a placeholder (the `ochart-ui` headless tests already run under `cargo test`).
- Documentation sections marked "to be confirmed after app merge" follow the approved plan/design specs and are verified against the running app before the beta release.
- No git tag, GitHub release or published artifact exists; publication is owner-gated and requires the full release checklist in [docs/testing.md](docs/testing.md).
