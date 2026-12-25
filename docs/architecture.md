# OChart architecture

> **Status (2026-12-26, `0.1.0-beta.1` development branch):** the crates below are merged and tested on `main`, including the own UI toolkit `ochart-ui` (issue #22, PR #42; see [docs/ui-toolkit.md](ui-toolkit.md)) and the **native app shell Phase A** (issue #23 part 1, PR #44): native window and Direct3D 11 loop, demo workspace/chart, watchlist, 1/2/4-pane layouts, session drawing tools, Settings, command palette, Import dialog (CSV/JSON to `.ochb` dataset on a background worker), workspace autosave/journal/recovery, themes, timezone switching, About/diagnostics, headless/golden tests and `ochart --smoke`. **Phase B (issue #23 part 2) is still pending:** studies UI, full drawing editing/persistence, alert delivery UI and webhook/DPAPI `SecretStore` wiring, replay UI, live venue feeds, imported datasets on charts, PNG/CSV/workspace exports and workspace import, the Windows UI Automation provider bridge, keyboard chart crosshair navigation, the in-app shortcuts screen and the local crash-log writer. `ochart` performs no network access in Phase A (demo data only). The approved architecture is recorded in [ADR 0001](adr/0001-architecture.md); binding rules are in AGENTS.md section 3.

OChart is a native Windows desktop charting workstation written in Rust (edition 2024, pinned toolchain 1.100.1, `x86_64-pc-windows-gnu`). It owns its chart engine, GPU renderer, UI toolkit, text layout, HTTP/1.1 + WebSocket clients, data layer and storage. External dependencies are limited to OS bindings and a small approved foundation allowlist: `windows` 0.101.0 (Win32/DXGI/D3D11/DirectWrite/COM/WinRT/UIA), `serde` + `serde_json`, and TLS through Windows SChannel. No charting, UI, windowing, async-runtime, webview or scripting crates are used. There is no server, no database and no listening socket.

## 1. Crate map

All crates live under `crates/`; the executable is `apps/ochart` (binary `ochart.exe`); repository automation is `xtask`; SDK examples are workspace members under `examples/`.

| Crate | License | Responsibility | Allowed internal dependencies |
|---|---|---|---|
| `ochart-core` | Apache-2.0 | Time/timeframe/bar/series types and invariants, civil time + bundled IANA tzdata, numeric formatting, IDs, errors. No IO, OS, UI, threads or network. | none |
| `ochart-sdk` | Apache-2.0 | Public extension contracts: `DataAdapter` (contract v1), `IndicatorDefinition` (contract v1), descriptors, requests, settings, outputs, errors. Contracts only. | `ochart-core` |
| `ochart-net` | AGPL-3.0-only | Own HTTP/1.1 + RFC 6455 WebSocket client over SChannel TLS, retries/backoff, rate limiter, cancellation, URL parsing. Backend crate (SChannel FFI isolated with `// SAFETY:`). | `ochart-core`, `windows` |
| `ochart-data` | Apache-2.0 | Normalization, UTC timeframe aggregation, revisioned series cache, CSV/JSON import, `.ochb` columnar format, imported dataset layout, gap detection, history merge, demo data. | `ochart-core`, `ochart-net`; `serde`, `serde_json` |
| `ochart-adapters` | AGPL-3.0-only | `DataAdapter` implementations: deterministic `PlaceholderAdapter` and wave-1 keyless venue adapters (Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit) with capability descriptors, rate limits and synthetic fixtures. | `ochart-core`, `ochart-sdk`, `ochart-data`, `ochart-net`; `serde_json` |
| `ochart-indicators` | Apache-2.0 | 9 built-in studies (`Sma`, `Ema`, `Vwap`, `BollingerBands`, `Rsi`, `Macd`, `Atr`, `Stochastic`, `Volume`), incremental/batch runtime with cache, bounded queue and cancellation, deterministic compute swarm. | `ochart-core`, `ochart-sdk` |
| `ochart-engine` | Apache-2.0 | Chart model, panes, price/time scales, ticks, series renderers, crosshair, interaction state machine, drawing tools/hit-testing, display-list emission. | `ochart-core`, `ochart-render` (draw-list types) |
| `ochart-gfx` | Apache-2.0 | GPU HAL contracts (`DrawFrame`, `Batch`, `Vertex`, `TextureUpload`, `GfxBackend`). | none |
| `ochart-gfx-d3d11` | AGPL-3.0-only | Direct3D 11 + DXGI backend behind `GfxBackend`: flip-model swap chain, runtime HLSL compile via `d3dcompiler_47.dll`, device-lost recovery. Only place with D3D11/DXGI calls. | `ochart-gfx`, `windows` |
| `ochart-text` | Apache-2.0 | Text service contracts, own layout (wrap, ellipsis, alignment, caret geometry), deterministic `BitmapTextRasterizer`. | `ochart-core` |
| `ochart-text-directwrite` | AGPL-3.0-only | DirectWrite glyph shaping/rasterization backend. Only place with DirectWrite calls. | `ochart-text`, `windows` |
| `ochart-render` | Apache-2.0 | Display-list vocabulary and interpreter (batching, tessellation, glyph textures), CPU reference rasterizer and own PNG encoder for deterministic headless goldens. | `ochart-core`, `ochart-gfx` (and `ochart-text` types) |
| `ochart-platform` | Apache-2.0 | OS service contracts: window, input event vocabulary, clock, clipboard, image codec, dialogs, notifications, paths, secrets, plus error type. | none |
| `ochart-platform-windows` | AGPL-3.0-only | Win32 backend: window + input pump, per-monitor DPI v2, clipboard, WIC codec, DPAPI secrets, notifications, file dialogs, `%LOCALAPPDATA%\OChart`. Only place with Win32 window/OS UI calls. | `ochart-platform`, `windows` |
| `ochart-ui` | Apache-2.0 | Own UI toolkit (merged #42): declarative element builder, eager logical layout, four themes mirroring the design tokens (dark, light, high-contrast dark/light with WCAG contrast unit tests), pointer/keyboard/focus routing, shortcuts, widgets, command palette, overlays (modals, menus, dropdowns, tooltips, toasts), virtual lists, semantics tree and display-list output. Headless interaction and golden tests in `crates/ochart-ui/tests`. See [docs/ui-toolkit.md](ui-toolkit.md). | `ochart-core`, `ochart-render`, `ochart-text`, `ochart-platform` |
| `ochart-storage` | AGPL-3.0-only | Workspace schema v1, append-only JSONL journal, atomic snapshots, crash recovery/quarantine, migrations, export/import, own SHA-256/HMAC. | `ochart-core`; `serde`, `serde_json` |
| `ochart-alerts` | AGPL-3.0-only | Bar-close alert rules and state machine, persisted dedupe/log, SSRF-safe webhook URL validation, HMAC-signed webhook delivery with retries and redaction. | `ochart-core`, `ochart-net`, `ochart-storage`; `serde`, `serde_json` |
| `ochart-replay` | AGPL-3.0-only | Leak-free replay view (`ReplayView`), cursor scheduler, speeds, buffering state. Independent of the engine. | `ochart-core` |
| `ochart` (`apps/ochart`) | AGPL-3.0-only | Composition root (Phase A app shell merged, #44): `app` (window/update loop, shell state, routing), `ui_shell` (top bar, watchlist, panes, tool rail, status strip, dialogs), `gfx_loop` (Direct3D 11 present loop, device-loss recovery, `--smoke` with `OCHART_SMOKE_OK` marker and optional PNG screenshot), `feed` (named background data worker for demo history/quotes/imports), `commands` (undo/redo stack + toolkit command registry), `state`/`prefs` (workspace + `app-prefs.conf` sidecar), `dialogs` (Settings, Import, About, recovery details), `probe` (headless work-off-UI-thread probe); plus CLI `fetch`/`spike-a`, `build.rs` + `build_support.rs` embedding icon/manifest/version resource, and headless/golden tests under `apps/ochart/tests/`. | all product crates |
| `xtask` | AGPL-3.0-only | Repository automation: `check`, `build`, `test-ui`, `fixtures`, `bench`, `package` (portable zip, installer, SHA-256, smoke test), `verify`. Not linked into the product. | `serde_json` |
| `example-adapter`, `example-indicator` | Apache-2.0 | SDK beta examples: CSV-backed `DataAdapter` and a custom `IndicatorDefinition` (Rate of Change). | `ochart-core`, `ochart-sdk` |

**Boundary enforcement.** `xtask/src/boundary.rs` reads `cargo metadata` and checks every workspace package against `CRATE_RULES` (internal dependencies plus the D8 foundation allowlist; dev-only `proptest`, `criterion`, `tempfile`). It also scans all crate sources: every non-backend root file must contain `#![forbid(unsafe_code)]`; only approved backend crates may use `unsafe` (each file needs a `// SAFETY:` comment); platform tokens (`windows::`, `DirectWrite::`, `D3D11CreateDevice`, `CreateWindowExW`, ...) are rejected outside platform/graphics backends. Dependencies point inward: `ochart-core` depends on nothing; UI and engine crates never call GPU or OS APIs directly.

## 2. Layers and rendering pipeline

```text
 ochart-core  <-  ochart-sdk  <-  ochart-adapters / ochart-indicators / examples
      ^              ^
      |              |
 ochart-net  <-  ochart-data        ochart-platform  <-  ochart-platform-windows
                                          ^
 ochart-gfx  <-  ochart-gfx-d3d11         |
      ^                                   |
 ochart-render  <-  ochart-engine    ochart-text  <-  ochart-text-directwrite
      ^                                   ^
      +------------- ochart-ui -----------+
                        ^
               ochart-storage, ochart-alerts, ochart-replay
                        ^
                   apps/ochart (composition root)
```

**Frame path (engine -> GPU).** The engine never touches Direct3D or DirectWrite. On each frame the app asks the engine for a `DisplayList` (rects, lines, polylines, polygons, text, clip push/pop in physical pixels). `ochart-render`'s interpreter tessellates shapes, lays out and rasterizes text through a `TextRasterizer` (DirectWrite in the app, `BitmapTextRasterizer` in headless tests), caches glyph textures across frames, turns clip regions into scissor rectangles and emits a backend-neutral `ochart_gfx::DrawFrame` (batched triangles + single-channel alpha textures). `ochart-gfx-d3d11` uploads the frame, draws with its own HLSL pipeline and presents the flip-model swap chain. The same `DrawFrame` renders through `ochart-render`'s CPU rasterizer for deterministic golden tests, so rendering logic is testable without a GPU. The Phase A app uses exactly this path (`ochart-ui` -> `ochart-render` -> `D3d11Backend`, vsync present; DirectWrite when available with the bitmap rasterizer as fallback), with a lost device recovered in place. `ochart --smoke` opens the real window, waits for demo data, renders the requested frames, prints `OCHART_SMOKE_OK frames=... size=... bars=... text=... elapsed_ms=...` and exits 0. Headless tests build the same `Ui`/`App` and rasterize the display list on the CPU with the bitmap rasterizer; nine committed CPU goldens live in `apps/ochart/tests/goldens/`. The M0 spike A proof (100k instanced candles through a separate spike pipeline in `ochart-gfx-d3d11`) remains available as `ochart spike-a`.

**Text.** `ochart-text` defines `TextStyle`, metrics, `RasterizedText`, the `TextRasterizer` trait and pure layout helpers (wrapping, ellipsis, alignment, caret/hit-test geometry). `ochart-text-directwrite` implements the rasterizer; `ochart_render` consumes coverage bitmaps.

## 3. Threading model

- **UI thread:** owns window messages, input routing, UI state, engine state, command/undo stack and rendering submission. It never blocks on network, disk imports or heavy compute.
- **Background data worker (Phase A, merged #44):** demo history generation, watchlist quote sampling and CSV/JSON import file reading/parsing run on a named `ochart-data` worker thread; results come back to the UI thread as messages polled per frame/tick. A `BlockingProbe` work hook in the headless tests proves the data work hook is only ever called off the UI thread. **Phase B** adds the live-feed I/O threads, webhook delivery worker and compute pool: bounded queues, cancellation tokens and message passing back to the UI thread for history fetch, dataset load, indicator computation and webhook delivery, with superseded work cancelled rather than queued without bound.
- **Adapters** are synchronous and callback-driven by contract; the composition root decides which thread calls `fetch` and how updates are queued to the UI thread. Each keyless venue adapter enforces its own client-side rate limit and documented depth caps.
- **Indicator runtime (`ochart-indicators::runtime`):** single-owner synchronous state machine with an LRU cache (default 64 entries), bounded job queue (default 32), supersession and cancellation; `apply` runs incremental appends when only new closed bars arrived and falls back to a full recompute otherwise. Forming previews run on a snapshot so closed state is never touched.
- **Compute swarm (`ochart-indicators::swarm`):** deterministic producer/reviewer workers with bounded retries, timeouts, a work-unit budget and structured logs; used for cross-checking study computations in tests/bench, not for UI thread work.
- **Alerts:** `evaluate_closed` is pure and runs on bar close on the owning thread; webhook delivery runs separately on a worker/I/O thread via `WebhookSender::deliver` (blocking network I/O with cancellation polling) and results are recorded back through `record_delivery`/`apply_delivery`.
- **Networking:** blocking sockets with timeouts and cooperative cancellation (`CancelToken`); no async runtime. TLS is SChannel through the approved `windows` foundation.
- **GPU:** the D3D11 backend maps device-lost errors and rebuilds device-dependent resources (`recover`); window resize recreates size-dependent targets without corrupting chart state.

## 4. Data flow

1. **Ingest.** **Phase A (merged #44):** the demo feed on the background worker generates deterministic synthetic closed bars (`DEMO` venue, e.g. 20,000 1m bars for `DEMO:BTCUSD`) and quote samples; the Import dialog reads CSV/JSON on the worker through `ochart_data::import_reader` and saves validated bars as a dataset. **Phase B:** a `DataAdapter` (keyless venue adapter or `PlaceholderAdapter`) emits `BarUpdate::Closed` / `BarUpdate::Forming` in chronological order; venue adapters fetch REST history, build higher timeframes from native bars (deterministic UTC buckets) and stream live updates over WebSocket. CSV/JSON import in `ochart-data` produces validated `ClosedBar` values and a row-level `ImportReport` (both merged in crates).
2. **Normalize and store in memory.** `ochart-data`'s `SeriesStore` keeps closed history strictly ascending and unique, applies forming revisions, finalizes a forming bar exactly once when its closed bar arrives, treats identical updates as idempotent, rejects conflicting/out-of-order closed bars and caps per-series length. Gap detection and history merge fill missing bars without silent rewrites.
3. **Persist.** Imported datasets are saved as `.ochb` (checksummed columnar file) plus a `.meta.json` sidecar. Workspace state (preferences, watchlists, layouts, studies, drawings, alerts, dataset metadata) is a validated schema-v1 document written through the append-only `journal.jsonl` and atomic snapshots with a previous-snapshot backup and quarantine of corrupt files.
4. **Compute studies.** Built-in studies run through `IndicatorRuntime` (incremental on new closed bars, snapshot-based forming previews); custom `IndicatorDefinition` studies run through their pure batch `compute`. Every study's batch and incremental results agree (built-ins are bit-identical by construction; independent Python reference vectors agree within 1e-8 relative).
5. **Chart and render.** `ochart-engine` holds panes, scales, series, overlays, drawings and crosshair state, transforms data-space anchors to pixels (drawings store only data-space anchors) and emits a `DisplayList` per frame. `ochart-render` converts it to a `DrawFrame`; `ochart-gfx-d3d11` draws it.
6. **Alerts.** On each closed bar the alert engine evaluates price-cross rules (above/below/either; once/every crossing), records dedupe keys, emits `AlertEvent`s for native notification/sound and, when configured, triggers signed webhook delivery with persisted attempt logs.
7. **Replay.** `ochart-replay` exposes a read-only `ReplayView` over closed bars up to the cursor; forming and live updates never enter the view, the scheduler drives the cursor by elapsed time at 1x/2x/5x/10x/50x, and the app rebuilds charts/studies/alerts from the revealed slice only.

## 5. Core invariants (never broken)

1. **Time:** stored timestamps are UTC epoch milliseconds (bar open time). Display timezones are view-only and use the civil-time module over bundled IANA tzdata.
2. **Bars:** strictly ascending unique `time`, finite OHLCV, valid ranges; sorting/dedupe/validation only in the data layer; `ClosedBar` and `FormingBar` are distinct types.
3. **Closed vs forming:** a forming bar is provisional; it never enters closed history, is never replayed and never triggers a bar-close alert; closing replaces it exactly once.
4. **No look-ahead:** any computation for bar `t` reads only bars with `time <= t`; replay exposes no bar to the right of the cursor; alerts evaluate after bar close.
5. **Indicators:** incremental equals batch within 1e-9 relative (built-ins bit-identical); independent reference within 1e-8 relative; golden and property tests over new-bar, forming-revision, gap and refetch sequences; warmup and degenerate cases documented.
6. **Aggregation and recovery:** higher timeframes aggregate from 1m in deterministic UTC buckets; gap detection/refetch/merge never duplicate or silently rewrite history.
7. **Alerts:** bar-close price-cross rules only; at most one trigger per rule, bar and condition; dedupe state persisted; webhooks HMAC-SHA256 signed over `timestamp || body`, timeouts, bounded retries, SSRF validation, redacted delivery log.
8. **Persistence:** versioned records, append-only journal + atomic snapshot with backup, forward migrations with tests, quarantine of corrupt files with visible warnings, data-space drawing anchors only.
9. **Explicit failure states:** live, reconnecting, stale, delayed, offline and replay are shown explicitly; stale data is never displayed as live.
10. **Frame and thread invariants:** the UI thread never blocks on network, disk or heavy compute; I/O and compute use bounded queues, cancellation and message passing; device loss and resize recover without corrupting state.

## 6. Security, privacy and extensions

- **Local first:** no server, accounts, telemetry, ads or automatic uploads. Outbound traffic is limited to enabled data adapters and user-configured webhooks. See [docs/security/threat-model.md](security/threat-model.md).
- **Untrusted input:** network frames, CSV/JSON imports, workspace files and provider payloads are validated with explicit size caps and typed errors; no panics on external input.
- **Secrets:** no bundled keys. In tree: rules and alert state keep only an opaque secret id; `ochart-alerts` defines the `SecretStore` trait and a `MemorySecretStore` for tests/headless use only; `ochart-platform-windows` provides the DPAPI `protect_secret`/`unprotect_secret` helpers; alert delivery details are redacted in the alert log. **Pending Phase B (issue #23 part 2; not current behaviour):** the app-side DPAPI-backed `SecretStore` implementation, the webhook-secret settings UI, alert/webhook delivery wiring and app-level log/crash redaction. The Phase A app shell stores no secrets and performs no network access.
- **Keyless data policy (ADR 0004):** keyless public venues for a private local instance only; tests use synthetic fixtures and local mock servers; real venue responses never committed; no hosted public data service or redistribution.
- **Extensions:** v1 extensions are Rust crates compiled into the workspace against `ochart-sdk` (contract v1); no runtime loading, scripts, bytecode or downloaded binaries. See [docs/sdk/README.md](sdk/README.md).
- **Portability:** everything except `ochart-gfx-d3d11`, `ochart-text-directwrite`, `ochart-platform-windows` and `ochart-net` (SChannel) is OS-independent; a later Linux/macOS port replaces only the platform, GPU and text backends.

## 7. Repository automation

`cargo xtask` (alias for `cargo run --package xtask --`) implements the gates in `xtask/src/`:

| Command | What it does |
|---|---|
| `check` | `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -D warnings`, `cargo test --workspace --locked`, crate boundary check, `cargo deny check`, gitleaks |
| `build` | release build of the whole workspace (LTO, strip, embedded icon/manifest/version resource via `apps/ochart/build.rs` + `windres`) |
| `test-ui` | runs the headless `ochart-render`, `ochart-ui`, `ochart-engine` and `ochart` snapshot/interaction suites on the CPU rasterizer; `OCHART_GPU_TESTS=1` adds the opt-in Direct3D 11 GPU smoke test |
| `fixtures` | write/verify deterministic synthetic benchmark fixtures |
| `bench` | release benchmark harness on deterministic fixtures |
| `package` | release build with `OCHART_REQUIRE_RESOURCES=1` (icon/manifest/version resource must embed), portable zip, Inno Setup installer, SHA-256 sums, packaged-exe GPU smoke test (`ochart.exe --smoke --frames 20`, marker `OCHART_SMOKE_OK`); `--skip-smoke` skips only the smoke run |
| `verify` | `check` + `build` + `test-ui` + `package` |

All public docs, ADRs and guides live under `docs/`. Detailed per-crate references: [engine.md](engine.md), [renderer.md](renderer.md), [platform.md](platform.md), [storage.md](storage.md), [alerts.md](alerts.md), [data-format.md](data-format.md), [adapters.md](adapters.md), [data-sources.md](data-sources.md), [studies.md](studies.md), [ui-toolkit.md](ui-toolkit.md), [sdk/README.md](sdk/README.md), [user-guide.md](user-guide.md), [shortcuts.md](shortcuts.md), [accessibility.md](accessibility.md), [security/threat-model.md](security/threat-model.md), [third-party-notices.md](third-party-notices.md), [testing.md](testing.md), [benchmarks.md](benchmarks.md), [design/](design/README.md).
