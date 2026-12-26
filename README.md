# OChart

**Open-source, native, local-first charting workstation for Windows** - fast candlestick charts, indicators, drawings, alerts and leak-free bar replay, built from scratch in Rust. No browser, no WebView, no Electron, no account, no server, no lock-in.

> **Status (2026-12-26, workspace version `0.1.0-beta.1`, not tagged or released yet):** the full M0-M8 feature set is merged and locally verified on the merged tree. The native Windows app (Win32 + Direct3D 11) now ships the Phase A shell **and** the Phase B integration: offline demo workspace and chart, watchlist, 1/2/4-pane layouts, timeframes, nine built-in studies on a background worker or deterministic compute swarm with settings/diagnostics, full drawing editing with data-space persistence, alerts with closed-bar evaluation, a DPAPI-backed `SecretStore` and signed webhook delivery, replay UI, seven keyless live venue feeds with explicit connection states and Retry, CSV/JSON import with mapping/preview and offline dataset panes, PNG/CSV/workspace exports and workspace import, background persistence/recovery, Windows UI Automation wiring and local sanitized crash/error logs. Supporting crates cover the own UI toolkit, chart engine, replay scheduler, renderer/CPU rasterizer/Direct3D 11 backend, platform/text layers, HTTP/1.1 + WebSocket client over SChannel, data engine and storage. M8 adds SDK beta examples, release packaging (portable zip <= 30 MiB, Inno Setup per-user installer, `SHA256SUMS.txt`, packaged-exe GPU smoke), an original app icon with embedded manifest/version resource, and the documentation set with real captures under [`docs/images/`](docs/images). There is **no browser, no server, no account, no telemetry and no bundled API key**. **No git tag or GitHub release has been published yet** - publication is owner-gated. Still open before public beta/v1.0: the M9 public beta (at least 2 weeks and at least 5 external reports), clean Windows 10 22H2 / Windows 11 VM installer/portable/restart checks, a multi-vendor GPU and 100/125/150/200% DPI + mixed-DPI multi-monitor matrix, a manual Narrator/Accessibility Insights and keyboard-only pass, a 1-hour real-endpoint live soak per venue, manual crash-log inspection, and release-budget acceptance; the exact local verification recorded on 2026-12-26 is in [docs/testing.md](docs/testing.md). Beta-hardening (#52) additionally ships the release binary as a Windows GUI-subsystem executable whose CLI modes attach to the parent console, moves alert webhook validation and DPAPI secret writes to a background worker, sends venue keepalive text, heals initial-open and reconnect gaps from REST history, loads live history in a small 299-bar first batch (500 before issue #57) with scroll-left older-history paging and cached revisits, and adds `ochart --bench-app` (app-level release timings in [docs/benchmarks.md](docs/benchmarks.md)). Workspace requires Rust 1.100.1 with the `x86_64-pc-windows-gnu` host (pinned in `rust-toolchain.toml`) and a GNU toolchain (`gcc`/`ld`/`windres`) on `PATH`; packaging also needs Inno Setup 6 (`ISCC.exe`).

## Screenshots

![OChart desktop app - GPU smoke frame of the demo workspace](docs/images/app-shell.png)

*Real Direct3D 11 frame from the issue #58 release build (`ochart.exe --smoke --frames 30 --screenshot docs/images/app-shell.png`, 1440x900 physical client on a 125%-DPI desktop, so the shell renders in its compact 1152x720-logical layout): top bar with venue/symbol/timeframe pickers and the Chart settings button, left drawing toolbar, 20,000-bar demo chart with volume lane and DirectWrite text, last-price tag with the candle-close countdown (`01:00`), right watchlist, and the bottom status strip with OHLC + signed change (`O 5,572.26 H 5,587.87 L 5,536.99 C 5,547.93 -24.33 (-0.44%)`).*

| Studies | Drawings | Alerts and webhooks |
|---|---|---|
| ![SMA overlay and RSI own-pane study with crosshair legend](docs/images/studies-legend.png) | ![Fibonacci retracement and measure drawing with selection handles](docs/images/drawings-fib-measure.png) | ![Alert rule editor with webhook URL and masked signing-secret field](docs/images/alerts-editor.png) |
| Built-in studies with overlay/own-pane plots, crosshair-aware legend and compute-swarm support (CPU golden). | All eight drawing tools plus Select, persistent data-space anchors, move/resize handles and measure/Fibonacci (CPU golden). | Closed-bar rules with direction, once/every, missed-bar policy, sound, optional webhook URL and masked signing-secret field (empty in this capture; DPAPI-backed) (CPU golden). |

More captures are in [`docs/images/`](docs/images) and referenced from [docs/user-guide.md](docs/user-guide.md): dark/light shells, 4-pane and compact 1024x640 layouts, studies legend, Fibonacci/measure drawings, alerts editor and history, notification center, replay active, live-feed error state, command palette, the Chart settings dialog and a custom chart style (gradient, custom candle colours, watermark, countdown, OHLC status line). All **22** app CPU goldens live under `apps/ochart/tests/goldens/`; `docs/images/` mirrors 14 of them (refreshed for issue #58) plus the real GPU/DirectWrite hero frame. The CPU goldens are deterministic bitmap-font renders for visual regression; the hero frame is the real GPU/DirectWrite app path.

## What works today on the merged tree

| Area | State |
|---|---|
| Desktop app (`apps/ochart`) | Native Win32 window + Direct3D 11 flip-model swap chain with device-loss recovery and per-monitor DPI; offline demo workspace (20,000 synthetic 1m bars for `DEMO:BTCUSD`), 1/2/4-pane layouts, eight timeframes, bundled 10-zone IANA display timezones, dark/light/high-contrast dark themes, Settings, command palette, About/diagnostics, `--smoke`; TradingView-style shell (top toolbar, left drawing toolbar, centre chart with right price scale + bottom time scale, right watchlist), **candle-close countdown** under the last-price label synced to venue server clocks (deterministic demo clock, local fallback, hidden in replay/dataset/offline), **Chart settings** dialog (split candle body/border/wick colours, solid/gradient background, grid/crosshair/scale/price-line toggles + colours, countdown, timezone, status-line OHLC, watermark) with hex validation, instant apply, sidecar persistence and Reset defaults, and bottom status-strip **OHLC + signed change/percent**; [docs/user-guide.md](docs/user-guide.md), [docs/shortcuts.md](docs/shortcuts.md) |
| Studies & compute swarm (`ochart-indicators`, `ochart-sdk`) | Nine built-in studies (SMA, EMA, VWAP, Bollinger Bands, RSI, MACD, ATR, Stochastic, Volume) with incremental/batch parity, golden Python reference vectors and property tests; app Indicator menu, Studies panel, descriptor-driven settings editor, overlay/own-pane plots, crosshair-aware legend, background worker, optional deterministic compute swarm with diagnostics and swarm-vs-single comparison |
| Drawings (`ochart-engine` + app) | Select plus eight tools (trend line, ray, horizontal/vertical line, rectangle, Fibonacci retracement, text, measure); data-space anchors persisted per pane slot; move/resize handles, `Ctrl` multi-select/multi-drag, copy/cut/paste/duplicate, `Delete`/`Backspace` deletion, right-click context menu (Delete drawing, Remove all drawings), palette remove-all command, lock/unlock, hide/show, z-order, text editing, magnet snap, Shift 45-degree constraint, measure stats, undo/redo (200 steps), deletions persisted across restart |
| Alerts & webhooks (`ochart-alerts` + app) | Closed-bar price-cross rules (above/below/either; once/every crossing; missed-while-closed policy), persisted dedupe/log in `workspace/alert-state.json`, Once exhaustion + Re-arm, redacted History with delivery attempts, DPAPI-encrypted webhook signing secret via the app's `DpapiSecretStore` (`secrets/<id>.bin`; plaintext never in workspace/logs/UI semantics), background delivery worker with HMAC-SHA-256 signing, SSRF-safe URL validation (local endpoints opt-in), bounded retries, native/in-app notifications, optional beep, chart level lines, replay alert-preview sandbox |
| Replay (`ochart-replay` + app) | Leak-free `ReplayView` over closed bars up to the cursor; start at first bar, current last bar, date/Unix ms/bar number; play/pause, step back/forward, 1x/2x/5x/10x/50x speeds, jump, buffering state, auto-pause at end, source-change lock while replaying, live updates buffered and applied on exit, sandboxed alerts never persisted or delivered |
| Live data (`ochart-net`, `ochart-adapters` + app) | Own HTTP/1.1 + RFC 6455 WebSocket client over SChannel TLS (including `WebSocket::read_message_timeout` for idle keepalive ticks); keyless wave-1 adapters for Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid and Deribit plus the deterministic `PlaceholderAdapter`; **complete instrument discovery** (`fetch_symbols` with Bybit/Coinbase cursor pagination: 5,481 listed symbols vs 54 defaults before - Binance 1,200, Bybit 467, OKX 1,260, Coinbase 899, Kraken 1,240, Hyperliquid 177, Deribit 238), per-venue catalog cache with 24 h TTL/stale-while-revalidate, ranked/capped symbol search with status/retry row, and a venue **server-clock helper** for countdowns; app Venue/Symbol pickers, 299-bar single-request first live history batch (plus forming bucket) with scroll-left `Loading older...` pagination up to venue depth, shared keep-alive HTTP client and cached per-venue adapter instances across history/older/gap/WebSocket workers, **persistent + in-memory closed-history cache** (`workspace/live-cache`, 24 h TTL, 48 files / 2,000 bars / 1 MiB per file / 12 MiB total, atomic writes on a background writer thread, corrupt files quarantined with a load warning) that paints cached bars in the same frame as `CONNECTING` while refreshing - never stale-as-live - and keeps cached bars as `OFFLINE` with header Retry when the refresh fails, **parallel WebSocket start** with bounded early-update/state buffering drained once history applies (latest socket state wins), venue keepalive text sent while idle, non-blocking initial-open and reconnect REST gap heal on a separate worker (the initial-open check runs once the socket has opened and REST history/clock are known) merged with `merge_history(KeepExisting)`, in-place forming/closed candle updates (no bar-vector clone per tick), background venue server-clock sync (`ochart-clock-<venue>`, 60 s refresh / 15 s retry, local fallback) driving the candle-close countdown, Retry after `OFFLINE`, explicit `CONNECTING`/`LIVE`/`RECONNECTING`/`STALE`/`DELAYED`/`OFFLINE`/`ERROR` states, venue terms/attribution/rate-limit metadata; synthetic fixtures and local mock-server tests; opt-in live smoke, symbol-discovery counts, real-endpoint first-batch timing and seven-venue app-level latency tests outside the gate; manual 1-hour per-venue soak still open |
| Data, import & storage (`ochart-core`, `ochart-data`, `ochart-storage`) | Validated bar/series/timeframe types, UTC aggregation, revisioned series cache, CSV/JSON import (delimiter/header/column aliases, timestamp unit detection/override, duplicate policy, row report, limits, cancel), `.ochb` columnar datasets with CRC; Import dialog with column mapping, preview and validation report, dataset panes labelled `DATASET`/`OFFLINE`; workspace schema v1 with append-only journal, atomic snapshots/backup, crash recovery/quarantine, migrations, export/import, own SHA-256/HMAC |
| Exports & workspace transfer (app) | PNG of the active pane (1x/2x, include/exclude drawings, CPU reference rasterizer + WIC encoder), CSV of bars + study plot columns, workspace JSON export, workspace JSON Replace/Merge import with validation and confirmation modal, background export/persistence workers |
| Windows UI Automation (`ochart-platform`, `ochart-platform-windows` + app) | `UiaTree` contract and `UiaBridge` COM providers (Invoke/Toggle/SelectionItem/Value patterns, focus/structure events) wired into the app window loop: per-frame semantics projection, push-on-change and action dispatch to the same handlers as pointer/keyboard input; headless `uia_flows` tests; manual Narrator/Accessibility Insights pass still open; [docs/uia.md](docs/uia.md) |
| Crash/error logging (app) | Panic hook + error logger write sanitized local text logs only under `%LOCALAPPDATA%\OChart\logs` (`crash-YYYYMMDD-HHMMSS-mmm.log`, `errors.log`); credential-like fragments, control characters and absolute Windows paths are redacted; never uploaded; text-only (no minidump writer) |
| Rendering, text & platform | `ochart-gfx` HAL, `ochart-render` display-list interpreter + CPU reference rasterizer + own PNG encoder, Direct3D 11 backend with device-lost recovery, `ochart-text` layout + DirectWrite backend, `ochart-platform` contracts + Win32 backend (window/input pump, per-monitor DPI v2, clipboard, WIC, DPAPI helpers, notifications, file dialogs) |
| UI toolkit (`ochart-ui`) | Declarative builder, layout, widgets, four themes (dark, light, HC dark, HC light) with WCAG contrast tests, focus routing, shortcuts, command palette, overlays, virtual lists, semantics tree, headless interaction/golden tests; [docs/ui-toolkit.md](docs/ui-toolkit.md) |
| SDK beta (`ochart-sdk`, contract v1) | Compile-in `DataAdapter` and `IndicatorDefinition` contracts with versioned descriptors; worked examples `examples/example-adapter` and `examples/example-indicator` build and pass tests (`cargo test -p example-adapter -p example-indicator`); [docs/sdk/README.md](docs/sdk/README.md) |
| Runnable binary & CLI | `ochart` (GUI; release builds are GUI-subsystem executables with no console window, while CLI modes `--version`/`--help`/`--smoke`/`--bench-app`/`fetch`/`spike-a` attach to the parent console and keep redirected pipes/files intact), `ochart --smoke [--frames N] [--screenshot <png>] [--size WxH]`, `ochart --bench-app [--bars N] [--panes 1\|4] [--frames N] [--size WxH] [--vsync]`, `--version`, `--help`; `ochart fetch` prints chart-ready CSV from the placeholder source; `ochart spike-a` opens the retained Direct3D 11 100,000-candle feasibility demo with mouse zoom/pan, resize, device-loss simulation and `--benchmark` |
| Packaging | `cargo xtask package` builds the release exe (embedded icon/manifest/version 0.1.0-beta.1, `panic = "abort"`), a portable zip with README/CHANGELOG/LICENSE/LICENSE-APACHE/THIRD-PARTY-NOTICES (<= 30 MiB budget), an Inno Setup per-user installer and `SHA256SUMS.txt` in `dist/`, then runs the packaged-exe smoke test (`ochart.exe --smoke --frames 20`, marker `OCHART_SMOKE_OK`); `--skip-smoke` skips only the smoke run; missing `windres` fails packaging |
| Quality gates | `cargo xtask check` (rustfmt, clippy `-D warnings`, workspace tests incl. app headless/golden suites, crate boundary check, `cargo deny`, gitleaks), `build`, `fixtures`, `bench`; `test-ui` (headless renderer/UI/engine/app suites; `OCHART_GPU_TESTS=1` adds GPU smoke); `package` (portable zip + installer + SHA-256 + packaged GPU smoke run); `verify` = check + build + test-ui + package. Final local results on the merged tree are recorded in [docs/testing.md](docs/testing.md) |

## Quick start

All commands are PowerShell, run from the repository root. Put `CARGO_HOME` (and `CARGO_TARGET_DIR` if you like) on a drive with room; keep `gcc`, `ld`, `windres`, `cargo-deny` and `gitleaks` on `PATH`.

```powershell
$env:CARGO_HOME = "<cargo-home>"        # adapt to your machine

# Gates
cargo xtask check                         # fmt, clippy -D warnings, tests, crate boundary, cargo deny, gitleaks
cargo xtask build                         # release build of the workspace (embedded Windows resources)
cargo xtask test-ui                       # headless renderer/UI/engine/app suites on the CPU rasterizer
$env:OCHART_GPU_TESTS = "1"; cargo xtask test-ui   # the same + opt-in Direct3D 11 GPU smoke test
cargo xtask bench                         # release benchmark harness on deterministic fixtures
cargo xtask package                       # dist/: portable zip, setup exe, SHA256SUMS.txt + packaged GPU smoke
cargo xtask verify                        # check + build + test-ui + package (release gate)

# SDK beta examples (issue #27)
cargo test -p example-adapter
cargo test -p example-indicator
cargo run -p example-adapter               # latest 8 closed 1m bars from the embedded CSV fixture
cargo run -p example-adapter -- 5m 4       # latest 4 aggregated 5m bars
cargo run -p example-indicator             # Rate of Change study over 8 synthetic bars

# App (release build recommended)
cargo run --release -p ochart               # opens the native window against %LOCALAPPDATA%\OChart
cargo run --release -p ochart -- --smoke --frames 20   # GPU smoke: prints OCHART_SMOKE_OK ... and exits 0
cargo run --release -p ochart -- --smoke --frames 30 --screenshot docs/images/app-shell.png
cargo run -p ochart -- --version            # prints OChart 0.1.0-beta.1
cargo test -p ochart --locked               # app unit, headless flow, golden and build_support tests
cargo test -p ochart --test goldens         # CPU golden snapshots (OCHART_BLESS_GOLDENS=1 to regenerate intentionally)
cargo run -p ochart -- fetch --symbol BTCUSD --timeframe 1m --bars 5
cargo run --release -p ochart -- spike-a   # Direct3D 11 100k-candle renderer demo (Esc closes)
cargo run --release -p ochart -- spike-a --benchmark
cargo run --release -p ochart -- --bench-app                    # app-level: 100k bars + 3 overlays, 1920x1080
cargo run --release -p ochart -- --bench-app --panes 4         # app-level: 4 panes x 10k bars

# Installer / portable artifacts are written to dist/ (gitignored; Inno Setup 6 required)
cargo xtask package --skip-smoke           # the same without the packaged-exe smoke run
```

- `ochart` (no arguments) opens the desktop app against `%LOCALAPPDATA%\OChart` with the offline deterministic demo workspace. Network connections happen only when you select one of the seven live venues or save a webhook URL. The full walkthrough (studies, drawings, alerts, replay, live feeds, imports, exports, data locations, troubleshooting) is in [docs/user-guide.md](docs/user-guide.md); keyboard shortcuts are in [docs/shortcuts.md](docs/shortcuts.md).
- `ochart --smoke` opens the real window, waits for demo data, renders the frames, prints `OCHART_SMOKE_OK frames=N size=WxH bars=... text=... elapsed_ms=...` (with `screenshot=...` when `--screenshot` is given) and exits 0. It uses a temporary workspace and makes no network connection.
- `ochart fetch` defaults: source `placeholder`, venue `DEMO`, symbol `BTCUSD`, timeframe `1m`, 120 bars, end time `2026-01-01T00:00:00Z`. `--bars 0` prints only the header; the last row of any non-empty request is the provisional forming bar (`state=forming`) and closed history rows are `state=closed`. Output is deterministic synthetic demo data, not market data.
- `ochart spike-a` opens a 1440x900 window with mouse-wheel zoom anchored at the cursor, left-drag pan, resize and Esc/close exit; `--benchmark` defaults to 300 uncapped frames at 1920x1080 with GPU event sync (`--vsync`, `--frames`, `--size`, `--simulate-device-loss-at` are available). Details and the measured M0 results are in [ADR 0002](docs/adr/0002-rendering-and-ui.md).
- Release `ochart.exe` is linked for the Windows GUI subsystem (PE subsystem 2), so no console window appears for the GUI. Command-line modes (`--version`, `--help`, `--smoke`, `--bench-app`, `fetch`, `spike-a`) attach to the invoking console and repair missing standard handles through `ochart_platform_windows::attach_parent_console()`; redirected stdout/stderr keep working for scripts and the packaged smoke check. Debug builds stay console-subsystem executables.
- `cargo xtask package` writes `dist/ochart-0.1.0-beta.1-windows-x64-portable.zip`, `dist/ochart-0.1.0-beta.1-windows-x64-setup.exe` and `dist/SHA256SUMS.txt`. Generated artifacts are gitignored and must never be committed. The packaged-executable smoke contract is `ochart.exe --smoke --frames 20` -> exit 0 and a stdout line containing `OCHART_SMOKE_OK`; see [docs/testing.md](docs/testing.md) for the installer/uninstaller contract, local verification evidence and the open release checks.

## Documentation index

| Document | Contents |
|---|---|
| [docs/user-guide.md](docs/user-guide.md) | Install (installer / portable), launching, demo workspace and shell tour, watchlists, timeframes, layouts, **studies**, **drawings**, **alerts & webhooks**, **replay**, **live venue feeds**, importing data, exporting and workspace transfer, Settings, keyboard shortcuts, data locations, privacy, troubleshooting, follow-ups and known limitations |
| [docs/shortcuts.md](docs/shortcuts.md) | Implemented keyboard shortcut reference for the merged app: toolkit built-ins, registered global commands, alerts/replay keys, studies/drawing/export commands, text/numeric fields, charts, watchlist, Tab order and what is not yet implemented |
| [docs/sdk/README.md](docs/sdk/README.md) | SDK beta: `DataAdapter` and `IndicatorDefinition` contracts, descriptors, settings, output rules, contract versions and 0.x compatibility policy, worked examples, how to add an extension and current limitations |
| [docs/architecture.md](docs/architecture.md) | Crate map and boundaries, layers and rendering pipeline, threading model and background workers, data flow, core invariants, security/extension model, xtask gates |
| [docs/security/threat-model.md](docs/security/threat-model.md) | Assets, trust boundaries, controls and residual risks for untrusted CSV/JSON/workspace files, malformed network frames, webhook SSRF, DPAPI secrets and redaction, local crash/error logs, no telemetry, supply chain, and the open manual/beta checks |
| [docs/accessibility.md](docs/accessibility.md) | Accessibility target, implemented shortcuts vs the M0 design target, focus model, semantics tree and UIA wiring status, never-color-alone rules, reduced motion, high contrast, DPI/text scaling, verification checklist (headless coverage merged; manual Narrator/Inspect pass and several UX follow-ups still open) |
| [docs/testing.md](docs/testing.md) | Gate and test reference (crates, SDK examples, app headless/golden suites, GPU smoke), `cargo xtask package` contract, smoke marker, final local reference-machine verification evidence, installer silent test, remaining manual/blocked release checks and known gaps |
| [docs/benchmarks.md](docs/benchmarks.md) | Benchmark method/hardware/build, final fixture-harness 10k/100k/1M re-run, engine display-list timings, 10-study incremental timings and compute swarm vs single-agent numbers, app-level `--bench-app` 100k+3-overlay and 4x10k timings/working set/cold start, live first-batch timing (mock and real endpoint), and what is not covered |
| [docs/third-party-notices.md](docs/third-party-notices.md) | Runtime and build-time dependencies with versions and licenses (`windows` 0.101.0, `serde`/`serde_json`, proc-macro chain incl. the narrow `unicode-ident` exception), bundled IANA tzdata 2026f (public domain), own assets and data; Phase B added no external crate |
| [docs/adapters.md](docs/adapters.md), [docs/data-sources.md](docs/data-sources.md) | Wave-1 keyless venue adapters (API, venue matrix, limits, fixtures, app wiring, opt-in live smoke) and the keyless-first source catalogue with terms snapshot |
| [docs/data-format.md](docs/data-format.md), [docs/storage.md](docs/storage.md) | `.ochb` format, CSV/JSON import rules, aggregation/gap/merge; workspace schema v1, journal/snapshot recovery, migrations, export/import, crypto, on-disk layout |
| [docs/studies.md](docs/studies.md), [docs/engine.md](docs/engine.md) | Indicator runtime and formulas, golden references, compute swarm, measured performance; chart engine, scales, drawing tools, replay API and benchmarks ([replay section](docs/engine.md#9-replay-ochart-replay)) |
| [docs/alerts.md](docs/alerts.md), [docs/renderer.md](docs/renderer.md), [docs/platform.md](docs/platform.md), [docs/uia.md](docs/uia.md) | Alert rules/state machine, webhook signing and SSRF validation, delivery log and DPAPI wiring; renderer/CPU rasterizer/D3D11 backend; platform/text services and UIA bridge; UI Automation contract, bridge, app wiring, tests and limitations |
| [docs/ui-toolkit.md](docs/ui-toolkit.md), [docs/design/README.md](docs/design/README.md) | Implemented UI toolkit (API, semantics tree, themes, headless goldens, M3 deviations) and the M0 design direction: tokens, wireframes, accessibility spec (design drafts; implemented behavior and limitations are in the app docs above) |
| [docs/adr/](docs/adr/0001-architecture.md) | ADR 0001 architecture/boundaries/allowlist, ADR 0002 rendering/UI spikes (with net annex), ADR 0003 license split, ADR 0004 keyless data sources |
| [CONTRIBUTING.md](CONTRIBUTING.md), [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md), [SECURITY.md](SECURITY.md), [CHANGELOG.md](CHANGELOG.md) | Issue -> branch -> PR -> review workflow and DCO, community standards, vulnerability reporting/local-data policy, complete change history and known limitations |

## Repository layout

| Path | Purpose |
|---|---|
| `crates/ochart-core` (Apache-2.0) | Time, timeframe, bar and series types and invariants, civil time + bundled tzdata, formatting |
| `crates/ochart-sdk` (Apache-2.0) | Public extension contracts: `DataAdapter`, `IndicatorDefinition`, descriptors, settings, outputs |
| `crates/ochart-net` (AGPL-3.0-only) | Own HTTP/1.1 and RFC 6455 WebSocket clients over SChannel TLS, retry/backoff and rate limiting |
| `crates/ochart-data` (Apache-2.0) | Normalization, aggregation, series cache, CSV/JSON import, `.ochb` files, gap recovery, demo data |
| `crates/ochart-adapters` (AGPL-3.0-only) | Deterministic `PlaceholderAdapter` and wave-1 keyless venue adapters with synthetic fixtures |
| `crates/ochart-indicators` (Apache-2.0) | Nine built-in studies, incremental runtime, golden vectors and deterministic compute swarm |
| `crates/ochart-engine`, `ochart-replay` (Apache-2.0 / AGPL-3.0-only) | Chart model, interaction, drawings, display lists; leak-free replay view and scheduler |
| `crates/ochart-gfx`, `ochart-render` (Apache-2.0), `ochart-gfx-d3d11` (AGPL-3.0-only) | GPU HAL, display-list interpreter + CPU rasterizer/PNG encoder, Direct3D 11 backend |
| `crates/ochart-text`, `ochart-text-directwrite` (Apache-2.0 / AGPL-3.0-only) | Text contracts + layout; DirectWrite backend |
| `crates/ochart-platform`, `ochart-platform-windows` (Apache-2.0 / AGPL-3.0-only) | OS/UIA service contracts; Win32 implementation (window/input, DPI v2, clipboard, WIC, DPAPI, notifications, dialogs, UIA bridge) |
| `crates/ochart-ui` (Apache-2.0) | Own UI toolkit: builder, layout, widgets, themes/tokens, routing, focus, command palette, overlays, semantics tree, display-list output, headless goldens |
| `crates/ochart-storage`, `ochart-alerts` (AGPL-3.0-only) | Workspace persistence/recovery/crypto; alert engine, persisted dedupe/log, SSRF-safe signed webhooks |
| `examples/example-adapter`, `examples/example-indicator` (Apache-2.0) | SDK beta worked examples (workspace members; tests and runnable demos) |
| `packaging/` | Original application icon (`ochart.ico`), application manifest (`ochart.manifest`), Inno Setup script (`ochart.iss`), packaging notes |
| `apps/ochart` (AGPL-3.0-only) | Composition root: desktop GUI, `--smoke`, headless/golden/UIA/flow tests, `fetch` and `spike-a` CLI, app modules for shell/UI, studies, drawings, alerts + `DpapiSecretStore` + webhook worker, replay, live feeds, export/import, background persistence, crash/error log writer, UIA projection/dispatch, resource embedding (`build.rs`/`build_support.rs`) |
| `xtask` (AGPL-3.0-only) | Repository automation: `check`, `build`, `test-ui`, `fixtures`, `bench`, `package`, `verify` |
| `docs/`, `fixtures/`, `bench/`, `scripts/` | Documentation, ADRs, captures (`docs/images/`); deterministic synthetic fixtures; benchmark harness; indicator golden vectors and independent Python reference |
| `.github/` | Windows CI workflow, issue/PR templates, CODEOWNERS |

## Current limits and follow-ups

| Area | State / what remains |
|---|---|
| Release status | Workspace version `0.1.0-beta.1`; **no tag, GitHub release or published artifacts**. Tagging, release creation and asset upload are owner-gated after the release checklist in [docs/testing.md](docs/testing.md). |
| Verification still open | Clean Windows 10 22H2 / Windows 11 x64 VM installer/portable/uninstall/restart runs; multi-vendor GPU (AMD/NVIDIA/Intel), 100/125/150/200% DPI and mixed-DPI multi-monitor matrix; manual Narrator/Accessibility Insights and keyboard-only pass; manual crash-log inspection; 1-hour live soak on every wave-1 venue; clean-install-to-first-chart timing; GPU-synced frame-time budget acceptance (the app-level benchmark measures CPU frame build + submission/readback, not per-frame GPU timestamps). Local reference-machine evidence is in [docs/testing.md](docs/testing.md). |
| M9 public beta | Not started: a public beta of at least 2 weeks with at least 5 external reports (or explicit owner risk acceptance), triage/fixes, workspace upgrade testing and final v1.0 docs/gates remain M9 work. |
| App UX follow-ups | Keyboard chart crosshair navigation and an in-app shortcuts screen; per-drawing colour/width/style editor and study visibility toggles; arbitrary saved layouts beyond four presets (schema supports up to 64 layouts of 32 panes; also own-pane title formatting); chart canvas/crosshair/drawings are not UIA elements and UIA lacks RangeValue/ExpandCollapse/Selection-container/Scroll/Text/live-region events; HC Light/system high-contrast mapping and automatic OS reduced-motion following are not wired; `DpapiSecretStore` covers the webhook signing secret only; crash logs are text-only (no optional minidump writer); alert rules/state/secrets are not transferred by Export workspace; replay runs on the active pane only with no drag scrubber; PNG export uses the CPU bitmap rasterizer; imported datasets do not yet populate the workspace datasets list; 100k-row import progress reporting is not implemented. |
| Live data fast-follows | Wave-1 keyless venues are shipped; wave-2 venues, Polymarket/Kalshi and daily FX reference remain tracked fast-follows (#10-#12) outside M8. Keyless data is for private local use, not redistribution; re-check venue terms before any release. |
| SDK/extensions | Compile-in Rust crates only (no runtime loader/scripts/plugins); there is no generic third-party extension registry UI (built-in studies and wave-1 venues are exposed). Crates are not published to crates.io during the beta. |

## Technology (from scratch, Rust)

- **Language:** Rust edition 2024, Cargo workspace (`crates/ochart-*`, `examples/*`, `apps/ochart`, `xtask`), pinned toolchain 1.100.1 (`x86_64-pc-windows-gnu`).
- **Platform:** Win32/WinRT through the official `windows` crate, isolated in `ochart-platform-windows` (plus the D3D11, DirectWrite and SChannel backend crates).
- **Rendering:** own 2D GPU renderer on Direct3D 11 + DXGI with own HLSL shaders behind `ochart-gfx`; own CPU reference rasterizer for deterministic tests and PNG export.
- **Text:** DirectWrite glyph rasterization behind `ochart-text`; own layout, caret, hit-testing and caching logic, with a deterministic bitmap rasterizer for headless goldens.
- **UI:** own UI toolkit in `ochart-ui`; no third-party UI framework.
- **Chart engine:** own engine (scales, axes, panes, series, crosshair, drawing geometry, replay view, display lists).
- **Data and storage:** own HTTP/1.1 + WebSocket clients over SChannel, venue adapters, normalization, aggregation, gap recovery, CSV/JSON import, columnar `.ochb` cache, versioned workspace files with journal. No database and no server.
- **Foundation crates only:** `windows` 0.101.0, `serde`/`serde_json`, Windows SChannel TLS, own SHA-256/HMAC. No charting, UI, windowing, async-runtime or webview libraries. See [docs/third-party-notices.md](docs/third-party-notices.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Every change starts as a GitHub Issue, lands through a Pull Request from a topic branch/worktree, needs an independent review approval and green required checks, and merges with squash merge into protected `main`. All commits need DCO sign-off (`git commit -s`); there is no CLA. By participating you agree to the [Code of Conduct](CODE_OF_CONDUCT.md).

## Security

See [SECURITY.md](SECURITY.md) and [docs/security/threat-model.md](docs/security/threat-model.md). OChart is local-first: no telemetry and no automatic uploads; crash/error logs are sanitized text files under `%LOCALAPPDATA%\OChart\logs` and are never uploaded; webhook signing secrets are stored only as DPAPI-encrypted blobs under `%LOCALAPPDATA%\OChart\secrets`. Report vulnerabilities privately through GitHub security advisories.

## License

- The application as a whole and non-reusable crates: `AGPL-3.0-only` (see [LICENSE](LICENSE)).
- Reusable crates listed in [docs/adr/0003-license.md](docs/adr/0003-license.md) and the SDK examples: `Apache-2.0` (see [LICENSE-APACHE](LICENSE-APACHE)).
- Third-party components and bundled timezone data: [docs/third-party-notices.md](docs/third-party-notices.md).
- Contributions require DCO sign-off; no CLA.

OChart is not affiliated with or endorsed by TradingView.
