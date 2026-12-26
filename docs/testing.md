# Testing and release verification

> **Status (2026-12-26, workspace version `0.1.0-beta.1`, not tagged or released):** the tree contains the final merged M0-M8 work, beta-hardening #52 (section 3.5), the merged upgrade run from issues #54-#58 (PRs #59-#63: module split, complete ticker lists, live-speed cache, drawing deletion/context menu, TradingView-style chart UI) which QA verified on fresh clone `c93aed7` (section 3.6), and the issue #64 QA follow-up delivered in a separate PR (not part of the `c93aed7` run; its own gate results are in the PR and CHANGELOG). Local reference-machine verification passed on the merged M0-M8 tree (section 3) and on the beta-hardening `fix/52-beta-hardening` worktree (section 3.5: `cargo xtask check`, `build`, `test-ui`, full `package` with packaged smoke, PE subsystem 2, console-attach and `--bench-app` evidence). `cargo xtask verify` (check + build + test-ui + package incl. the packaged GPU smoke run), `cargo xtask bench` (full 10k/100k/1M fixture harness), `OCHART_GPU_TESTS=1 cargo xtask test-ui` (adds the Direct3D 11 GPU smoke test) and a local silent installer install/uninstall test are recorded in section 3. **No git tag or GitHub release has been published**; the manual and blocked checks in section 4 - clean Windows 10 22H2 / Windows 11 VMs, multi-vendor GPU and DPI matrix, manual Narrator/Accessibility Insights/keyboard-only pass, 1-hour per-venue live soak, manual crash-log inspection, release-budget acceptance and the M9 public beta - have **not** been run and remain open before public beta/v1.0/publication (owner-gated).

All commands run from the repository root in PowerShell with the pinned toolchain (Rust 1.100.1, host `x86_64-pc-windows-gnu`) and a GNU toolchain (`gcc`/`ld`/`windres`) on `PATH`. `cargo xtask` is a cargo alias for `cargo run --package xtask --`.

```powershell
$env:CARGO_HOME = "<cargo-home>"   # keep caches/build output off small system drives
cargo xtask check                   # fmt, clippy -D warnings, tests, crate boundary, cargo deny, gitleaks
cargo xtask build                   # release build of the workspace (LTO, strip, panic=abort, embedded Windows resources)
cargo test -p ochart --locked       # app unit, headless-flow, golden and build_support tests
cargo test -p ochart --test goldens # CPU golden snapshots (OCHART_BLESS_GOLDENS=1 to regenerate intentionally)
cargo run --release -p ochart -- --smoke --frames 20   # real window + Direct3D 11 smoke, prints OCHART_SMOKE_OK ...
cargo xtask test-ui                 # headless renderer/UI/engine/app suites on the CPU rasterizer (OCHART_GPU_TESTS=1 adds GPU smoke)
cargo xtask package                 # portable zip, Inno Setup installer, SHA-256 sums + packaged-exe GPU smoke run
cargo xtask package --skip-smoke    # the same without the smoke run
cargo xtask bench                   # full release fixture harness (10k/100k/1M bars) -> bench/out/report.{md,json}
cargo xtask verify                  # check + build + test-ui + package
```

## 1. What each gate covers

| Gate | Contents |
|---|---|
| `cargo xtask check` | `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings` (with `missing_docs`, so every public item needs rustdoc); `cargo test --workspace --locked`; `xtask::boundary` (`cargo metadata` dependency rules + source scan for `unsafe` and platform tokens); `cargo deny check` (licenses, advisories, yanked, bans, sources); `gitleaks detect` over the worktree |
| `cargo xtask build` | `cargo build --workspace --release --locked` (LTO thin, `codegen-units = 1`, symbols stripped, `panic = "abort"`). `apps/ochart/build.rs` (helpers in `build_support.rs`, tested under `cargo test -p ochart`) compiles `packaging/ochart.ico`, `packaging/ochart.manifest` and a `VERSIONINFO` block with `windres` and links them into `ochart.exe`; if `windres` is unavailable the plain workspace build skips the resource step with a cargo warning (and re-runs once `WINDRES`/`PATH` changes) |
| `cargo xtask fixtures` | writes or verifies (`--check`) deterministic synthetic benchmark fixtures |
| `cargo xtask bench` | release-mode fixture harness on deterministic synthetic data ([benchmarks.md](benchmarks.md)) |
| `cargo xtask package` | described in section 2 |
| `cargo xtask test-ui` | runs `cargo test --locked -p ochart-render -p ochart-ui -p ochart-engine -p ochart`; with `OCHART_GPU_TESTS=1` also runs the ignored release test `ochart-gfx-d3d11 --test gpu_smoke` |
| CI | `.github/workflows/ci.yml` (Windows) runs `cargo xtask check` and `cargo xtask build` on pushes and pull requests; the GPU smoke run and installer packaging run locally in `cargo xtask package` |

Test suites live next to the code they cover. Highlights:

- **ochart-core / ochart-data / ochart-storage / ochart-alerts / ochart-adapters / ochart-net:** unit, golden-reference and property-style tests using synthetic data and local mock servers; storage crash-injection and corruption suites; SSRF validation, signing and redaction tests; FIPS/RFC crypto vectors. `ochart-net` `tests/ws_tests.rs` includes the #52 idle-timeout tests for `WebSocket::read_message_timeout`: idle expiry returns `Ok(None)` and later frames still read cleanly, timeouts never tear a partially received frame, and cancellation wakes an idle timeout wait promptly. Live venue smoke tests are opt-in and ignored by default.
- **ochart-indicators:** golden vectors against the independent Python reference (`scripts/reference_indicators.py`), incremental-vs-batch parity, property tests with a deterministic PRNG, incremental performance guard and the deterministic compute swarm benchmark.
- **ochart-engine / ochart-replay / ochart-render / ochart-text / ochart-platform / ochart-platform-windows:** CPU-rasterizer golden snapshots, interaction state machines, layout/caret geometry, rollback and prefix-stability tests, replay scheduler determinism, UIA contract/bridge unit tests and the opt-in GPU smoke test. `ochart-platform-windows` unit tests also cover #52 `attach_parent_console()` (idempotent; valid/redirected stdout handles are never replaced) and `process_memory_counters()`/`process_working_set_bytes()` (K32GetProcessMemoryInfo). `ochart-engine` `tests/chart_experience.rs` (12 tests: #58 + #70) covers countdown placement/avoidance/edge flip/hidden cases and formatting, split candle colours, 32-band gradient + watermark z-order, grid/crosshair/price-line/axis-colour switches, hidden-scale layout/transforms and 2 new engine goldens (`custom_style_watermark_countdown.png`, `minimal_chart_hidden_scales.png`); the other 10 engine goldens are unchanged. #70 adds `candle_part_visibility_hides_body_border_and_wick_per_direction` (every body/border/wick up/down flag alone and all-up hidden: outline-only rects, borderless fills, wick lines, untouched other direction, all built-in themes default to `CandlePartVisibility::ALL`) and `doji_bars_follow_combined_part_switches_and_filled_bodies_keep_custom_colours` (neutral doji wick/tick follow the combined up/down switches, border flags ignored, filled custom colours kept).
- **ochart-ui:** headless toolkit tests (`tests/interaction.rs`, `overlays.rs`, `text_input.rs`, `regressions.rs`) and CPU-rendered goldens (shell in dark/light/high-contrast, modal, palette, menu, dropdown, tooltip, toast, tabs, virtual list); theme contrast unit tests.
- **ochart app (Phase A shell #44, Phase B1 #23 part 2a, Phase B2 #23 part 2b, UIA wiring #48/#50):** unit tests in `apps/ochart/src/` (CLI, fetch, spike-a, feed, commands, state, prefs, UIA dispatch tree, crash-log formatting/redaction); `apps/ochart/tests/headless_flows.rs` drives the real `App` headless with synthetic `InputEvent`s (16 tests: demo startup, background worker ticks, symbol search and timeframe switching, layouts/pane activation, chart wheel zoom/drag pan/crosshair/zoom commands, dialogs/palette/theme/settings persistence, watchlist add/remove/undo, undo/redo past 100 edits, recovery banner + corrupt quarantine, the off-UI-thread `BlockingProbe`, explicit feed states, import dialog on the worker, native-browse injection + import cancel, keyboard focus/shortcuts/Esc, drawing placement/selection/delete/hide/lock, layout+pane+settings restore). Phase B suites:
  - `drawing_flows.rs` (6), `studies_flows.rs` (8), `export_import_flows.rs` (7), `persistence_phase_b.rs` (5), `crashlog.rs` (4: log formatting, credential/path redaction, collision-safe file naming, error-log append).
  - `alerts_flows.rs` (19; #52 added 2 + review round 3): DPAPI secret store roundtrip/ciphertext, rule editor create/edit/invalid/toggle/delete, closed-bar-only trigger + forming never triggers, once/re-arm vs every crossing, missed policy ignore/evaluate, DPAPI secret absent from workspace/logs/UI, local `TcpListener` webhook receiving exactly one signed delivery per eligible bar with HMAC verification, restart dedupe + no re-delivery, retry attempts in the redacted log, SSRF opt-in block, notification center/toast/native+beep switches, alert level line alert-colour pixels and muted disabled line/tag, worker probe counters, corrupt + oversized state quarantine, masked webhook-secret input with redacted `Debug` and no plaintext in semantics/UIA/display list. #52: `alert_webhook_save_is_async_and_never_blocks_ui_thread` injects a gated slow validator + recording secret store and proves Save closes the editor immediately, frames keep ticking while DNS/DPAPI is blocked on the `ochart-alert-save` worker, a trigger while `Pending` logs `Blocked("webhook validation is pending")`, validation failure keeps the rule with a disabled webhook + toast/notification/blocked-log entry without leaking URL query or secret, a later valid save stores the secret on the worker, editing without re-entering the secret has the worker call `contains` (recorded with thread id, never on the UI thread), a missing blob yields the sanitized disabled-webhook failure without storing anything, and delete queues secret removal on the worker; every `validate`/`contains`/`store`/`remove` call is asserted off the UI thread and `BlockingProbe` violations stay 0. Review round added `stale_webhook_save_result_from_earlier_save_is_ignored` (generation token drops an older save's failure so it cannot overwrite a newer Valid state or raise a phantom notification/toast), `stale_webhook_save_result_for_deleted_rule_is_ignored`, and `alert_save_shutdown_is_bounded_while_validator_blocked` (`App::shutdown` returns < 3 s while the validator is blocked; worker detaches after the 500 ms grace). `webhook_url_syntax_check_is_dns_free_and_rejects_bad_inputs` covers the UI-thread syntax check and error redaction.
  - `replay_flows.rs` (19): 10k-bar deterministic controller across speeds/pause/resume/stalls, buffering at low availability, start modes/jump inputs and impossible-date rejection, replay bar controls/keys/auto-pause, no-lookahead canary for chart + studies + sandbox alerts, source-reset lock matrix while paused and playing (venue, symbol, watchlist click, timeframe, dataset open), undo/redo ending replay cleanly (paused/playing + view-change undo), workspace import ending replay before apply, sandboxed replay alerts with no persisted state/notifications/webhooks while live evaluation still delivers after exit, live updates buffered and applied on exit, drawings visible, forming hidden/restored, `REPLAY` chip only on the replaying pane + level lines on matching panes.
  - `live_feed_flows.rs` (16 + 1 ignored opt-in timing probe) against local mock HTTP + WebSocket servers: history load + forming/closed replacement once, reconnect healing without duplicates, malformed messages ignored/logged, cancel on source change, per-pane error isolation, stale/delayed via injected clock, venue metadata in About + symbol picker, 1000-row watchlist virtualization budget, reconnect exhaustion -> OFFLINE with header Retry -> healed LIVE without duplicates, same-venue re-selection retrying an OFFLINE feed. #52 added: `live_socket_sends_venue_keepalive_text_while_idle` (mock WS server reads keepalive text frames at an overridden 400 ms interval, injects a kline event 240 ms after the first keepalive and records instants: spacing is ~one interval and the next keepalive arrives a full interval after the traffic, proving received traffic resets the idle timer), `live_reconnect_refetches_rest_history_and_heals_bars_closed_during_outage` (range-history mock server records `limit`/`endTime`; bars appended while the socket is down are fetched on reconnect, merged with `KeepExisting`, sorted/contiguous/finite, forming re-established and a resumed WS bar applied), `live_initial_history_is_small_and_scroll_left_pages_older_bars_until_exhausted` (initial batch + 4 x 500 = 2,299-bar range server with 700 ms older-page delay: initial paint = one request with `limit=300` for 299 closed bars, a live WS forming bar and attached SMA overlay study are established, left-edge drags load 4 pages of 500 with `Loading older...` visible, viewport/right edge preserved, zero duplicates, the forming bar kept and the SMA study recomputed Ready with the correct last value on every prepend, the fifth probe returns no closed bars and stops further requests), `older_history_failure_backs_off_exponentially_and_recovers` (range server answers older pages with HTTP 500: 15 idle frames spawn no extra request, still inside cooldown at 1.5 s, retries after the 2 s / 4 s / 8 s cooldowns are verified, then recovery clears the error and the next successful page resets the backoff), `initial_open_gap_refetch_heals_bar_closed_between_history_snapshot_and_socket_subscribe` (delayed range-server response + early WebSocket connect; a bar appended after the initial REST snapshot and never sent over the socket is healed by the initial-open gap refetch once history applies, with a small as-of-now limit covering the missing bars), `early_live_then_disconnect_before_delayed_history_never_shows_live` (socket connects and drops before delayed history lands; the latest socket state wins, the pane stays `RECONNECTING` and no `LIVE` transition is ever recorded), plus the ignored `live_first_batch_real_venues_timing` probe (Binance/Coinbase, `LIVE_INITIAL_HISTORY_BARS` = 299 bars, counts/timings only).
  - Issue #57 added `live_latency_flows.rs` (5 deterministic mock tests + 1 ignored real-venue probe): uncached first paint in one REST page at 100 ms injected link latency (<= 2 s), cached in-session/disk-restart same-frame paint in `CONNECTING` (<= 1 s, never `LIVE` before the refresh), cached symbol and timeframe revisits, WS send -> chart forming/closed update <= 500 ms on both uncached and cached paths with early pre-refresh socket ticks buffered and drained on `LIVE`, refresh HTTP 500 keeping cached bars as `OFFLINE` with header Retry then recovering, 24 h TTL expiry re-fetch and restart persistence; the opt-in `real_venues_first_paint_latency` (all seven public venues, uncached run + disk-cached restart run, counts/timings only) is recorded in [benchmarks.md](benchmarks.md) section 5.2. `history_cache` unit tests (11) cover roundtrip/reload, TTL expiry, throttled disk saves, 2,000-bar truncation, corrupt/oversized/misnamed/non-UTF-8 quarantine + warnings, strict row/header validation, stale temp cleanup, entry eviction, load bounds, writer TTL sweep and skipping non-positive app-clock stores at `App::open` so no unloadable/quarantined file is written before the first tick; `ochart-data` adds a `SeriesStore::forming` accessor test.
  - `uia_flows.rs` (6): semantics -> `UiaTree` projection incl. description propagation, Invoke, SetValue/Toggle, Select on tabs + watchlist rows, Focus/rejection, allocation-free virtual-list item index lookup beyond 5000 with a cap.
  - `chart_ui_flows.rs` (15 tests: 7 Chart settings-related + 8 countdown/status/layout): #70 - dialog covers the left vertical TabList (Symbol, Status line, Scales and lines, Canvas), all controls on each tab, footer Reset defaults/Cancel/OK, toolbar/Settings/palette entries and fits 1024x640 on every tab without scrolling (asserts zero modal body scroll from the tab-list top); every colour row (opened through the picker) and every switch/dropdown previews live on the theme/display list/status/timezone while OK commits without resetting view/drawings/studies; colour picker presets, valid/invalid hex (error keeps previous preview), opacity numeric + slider mouse/keyboard, Use theme default, Tab/Space keyboard activation and Esc closing only the picker; picker effective default/current/hex/preset highlight agree with the dialog row for Candle body up and Gradient top under a custom Background override (both solid and gradient modes); Cancel/Esc revert charts/settings/timezone, Reset defaults resets the preview immediately while Cancel restores the snapshot and OK commits defaults; persistence/reload of all colour + visibility keys, corrupt sidecar line ignore, workspace mirror and reset defaults. #58/#64 - countdown across all 8 timeframes and literal labels; demo clock rollover and replay/dataset hiding; localhost mock server with a +3.5 s clock offset drives the live countdown `00:52`, forming-bar status updates and Live-to-Stale retention; clock failure falls back to local clock with 15 s retry; offline hides the countdown and Retry heals it; status OHLC + signed change for hover/toggle/replay cursor; micro-priced pane labels; layout geometry and toolbar/status non-overlap at 1024x640, 1440x900 and 1280x800 at 125% DPI; UIA Focus+Invoke first-Esc close with focus on the tab list.
  - `drawing_delete_flows.rs` (7, #56): click-select handles and Delete/Backspace with undo/redo; suppression in text/numeric fields, modals and palette plus chart-click blur; right-click context menu delete/remove-all/Esc/click-away/disabled item/keyboard; empty-canvas menu and no-drawings no-op; palette remove-all + toast Undo + active-pane scope; autosave/shutdown-flush reload persistence; DPI logical placement.
  - `symbol_catalog_flows.rs` (9, #55): live venue catalog fetch, ranked search, selecting a non-default symbol and loading its candles; cache persist/reload without refresh; stale-while-revalidate refresh; catalog failure keeps defaults with status row and Retry recovery; Coinbase cursor pagination; venue switch keeps a valid catalog symbol or falls back to the default; capped results with status row; active symbol past the cap and empty-search no-op; corrupt cache quarantine.
  - `apps/ochart/tests/goldens.rs` compares **26** committed CPU goldens (decoded through WIC) plus the file-existence check (27 golden tests): `shell_dark`, `shell_light`, `shell_high_contrast`, `command_palette`, `settings_modal`, `import_dialog`, `layout_four_panes`, `pane_error_state`, `drawing_tool_and_selection`, `drawing_fib_measure_handles`, `drawing_context_menu`, `studies_pane_legend`, `study_settings_modal`, `export_dialog`, `alerts_editor`, `alerts_history`, `notification_center`, `replay_active`, `live_feed_error_state`, `chart_settings_modal`, `chart_settings_status_line`, `chart_settings_scales_lines`, `chart_settings_canvas`, `chart_settings_picker`, `custom_chart_style`, `layout_1024x640`. #70 re-blessed `chart_settings_modal` (left-tab dialog, Symbol tab default) and added the four new Chart settings goldens; the other 21 app goldens stayed byte-identical. `apps/ochart/tests/build_support.rs` covers the pure resource-planning helpers of `build.rs` (5 integration tests + 3 helper tests = 8). Regenerate goldens intentionally with `OCHART_BLESS_GOLDENS=1 cargo test -p ochart --test goldens` and inspect every changed PNG.
- **SDK examples:** `cargo test -p example-adapter` (8 tests: strict CSV parsing, closed-bar emission, cutoffs, caps, complete-bucket UTC aggregation for every timeframe) and `cargo test -p example-indicator` (9 tests: descriptor shape, hand-computed ROC values in both modes, warmup, empty input, zero-base case in percent mode, zero-base absolute change, invalid settings, no future-bar reads).
- **xtask:** unit tests for the crate-boundary rules, fixture generator, benchmark harness and packaging primitives (CRC-32, SHA-256 FIPS vectors, zip structure, version formatting).

## 2. `cargo xtask package`

```powershell
cargo xtask package [--skip-smoke]
```

What it does, in order:

1. Runs `cargo build --release --locked -p ochart` with `OCHART_REQUIRE_RESOURCES=1` (a missing or failing `windres`, or a non-Windows-GNU target, fails packaging instead of producing a resource-less executable) and verifies the release `ochart.exe` in the resolved Cargo target directory: `CARGO_TARGET_DIR` when set (absolute, or relative to the repository root), otherwise `target/`.
2. Stages the portable folder under `<target-dir>/package/ochart-<version>-windows-x64-portable/`: `ochart.exe`, `README.md`, `CHANGELOG.md`, `LICENSE`, `LICENSE-APACHE`, `THIRD-PARTY-NOTICES.md` (copied from `docs/third-party-notices.md`).
3. Writes `dist/ochart-<version>-windows-x64-portable.zip` with the standard library only (stored entries, CRC-32, fixed DOS timestamp for reproducible archives). The zip must stay within the **30 MiB** release budget or packaging fails.
4. Compiles `packaging/ochart.iss` with **Inno Setup 6** (`ISCC.exe`) to `dist/ochart-<version>-windows-x64-setup.exe`: per-user install to `{localappdata}\Programs\OChart` (or a custom `/DIR=`), no admin rights, Start Menu shortcut (`{userprograms}\OChart\OChart`), optional desktop icon, uninstaller that keeps user data in `{localappdata}\OChart` by default (interactive uninstall asks once before deleting it; silent uninstall never deletes it). `ISCC` is resolved from the `ISCC` environment variable, `%ProgramFiles(x86)%\Inno Setup 6`, `%ProgramFiles%\Inno Setup 6`, `%LOCALAPPDATA%\Programs\Inno Setup 6` or `PATH`.
5. Writes `dist/SHA256SUMS.txt` with `<sha256>  <file name>` lines for the zip and the installer (own SHA-256 implementation, FIPS vectors tested).
6. Unless `--skip-smoke` is given, runs the **packaged-executable smoke test**: launches the staged portable `ochart.exe` (the exact file that goes into the zip) with `ochart.exe --smoke --frames 20`, expecting **exit code 0** within 120 s and a line on **stdout** that contains `OCHART_SMOKE_OK`. `--smoke` opens the real Win32 window with the Direct3D 11 backend, waits for deterministic demo data, renders the frames (optional `--screenshot <png>` saves the last frame), prints `OCHART_SMOKE_OK frames=20 size=<W>x<H> bars=<n> text=<backend> elapsed_ms=<n>` and exits 0; it uses a temporary workspace and makes no network connection. Release `ochart.exe` is a Windows GUI-subsystem executable (PE subsystem 2, no console window for the GUI); since #52 every non-empty argument list calls `ochart_platform_windows::attach_parent_console()` before any output, which attaches to the parent console and opens `CONOUT$`/`CONIN$` for missing standard handles while leaving the valid redirected stdout/stderr handles used by this smoke test (or shell pipes/files) untouched. The smoke run needs a desktop session with a working Direct3D 11 device; on failure the command prints exit status and stdout/stderr previews and exits non-zero. `--skip-smoke` skips only this smoke run (development convenience; release evidence uses the default run).

Generated artifacts live in `dist/` (gitignored) and must never be committed. `dist/SHA256SUMS.txt` is the checksum file published with a release. Release tags, GitHub releases and publishing assets remain owner-gated.

## 3. Final local reference-machine verification (2026-12-26)

Environment: merged `main` at commit `842376e` (work branch `feat/27-final-docs-verify`), reference machine (AMD Ryzen 5 2600 6C/12T, 12 GB RAM, Windows 10 Pro 22H2 build 19045, Radeon RX 570), Rust 1.100.1 `x86_64-pc-windows-gnu`, `CARGO_HOME` on `E:`, GNU `windres` and Inno Setup 6 on `PATH`. Logs/artifacts were kept in a temporary folder outside the repository and are not committed. This is **local reference-machine evidence**, not a clean-VM or multi-GPU certification.

### 3.1 `cargo xtask verify` (check + build + test-ui + package)

```powershell
$env:CARGO_HOME = "<cargo-home>"
cargo xtask verify
```

**Result: exit code 0**, wall time **1068.27 s (17 min 48 s)** including cold debug and release builds. Stage results from the run log:

| Stage | Result |
|---|---|
| `cargo fmt --all -- --check` | Clean (exit 0) |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Clean (finished dev profile in 2m 32s after initial compile) |
| `cargo test --workspace --locked` | All workspace unit/integration/golden/doc tests green, 0 failed (test profile finished in 3m 56s); app flow suites green: headless 16, alerts 14, replay 19, live feeds 10, studies 8, export/import 7, drawing 6, UIA 6, persistence Phase B 5, crashlog 4, build_support 8; 18 CPU goldens compared through WIC |
| Crate boundary check | `crate boundary check passed (22 packages via cargo metadata + source scan)` |
| `cargo deny check` | `advisories ok, bans ok, licenses ok, sources ok` |
| `gitleaks detect --no-git --source . --config .gitleaks.toml --redact --no-banner --exit-code 1` | `no leaks found`; `xtask check: all gates passed` |
| `cargo build --workspace --release --locked` | Success (release profile finished in 4m 45s) |
| `cargo xtask test-ui` (default) | `xtask test-ui: headless suites passed`; GPU test reported opt-in (not run in this command; run separately in 3.3) |
| `cargo xtask package` | Success (release build finished in 1m 37s; `ISCC.exe` compiled `packaging/ochart.iss`); artifacts in `dist/`: portable zip **3.80 MiB (3,988,639 bytes)**, installer **3.41 MiB (3,571,163 bytes)**, `SHA256SUMS.txt` (219 bytes) |
| Packaged-exe GPU smoke (`--smoke --frames 20`) | Exit 0, stdout marker: `OCHART_SMOKE_OK frames=20 size=1440x900 bars=20000 text=DirectWrite elapsed_ms=592`; `xtask package: packaged smoke test passed (exit 0, marker OCHART_SMOKE_OK)`; `xtask package: done` |

`dist/SHA256SUMS.txt` was cross-checked with `Get-FileHash -Algorithm SHA256`:

- `ochart-0.1.0-beta.1-windows-x64-portable.zip`: `fe754c1128d97663ca6046a1198b7e808ba7d75dce9a1eda0641cfe04c7ee924`
- `ochart-0.1.0-beta.1-windows-x64-setup.exe`: `cb9be8c9a94751b66f59965615dedf16d76eec68563fdf2b290ec8d0fdb2cc64`

### 3.2 `cargo xtask bench` (full fixture harness)

```powershell
cargo xtask bench
```

**Result: exit code 0**; report written to `bench/out/report.md` and `bench/out/report.json` (gitignored; 5,442 bytes Markdown). Report metadata: generated `2026-12-25T23:30:57Z` (2026-12-26 07:30 local), rustc 1.100.1, release harness, full mode (10k/100k/1M), generator v1, seed = bar count, AMD Ryzen 5 2600 (6C/12T), 11.9 GiB RAM, Windows 10 Pro 19045. All harness self-checks (bar validation, normalization count, 5m bucket count, matching CSV FNV-1a digests) passed.

Selected p50 timings (full table, throughput and notes in [benchmarks.md](benchmarks.md)):

| Benchmark | 10k p50 | 100k p50 | 1M p50 | Unit |
|---|---:|---:|---:|---|
| generate | 1.640 | 21.329 | 212.695 | ms/op |
| validate | 0.1080 | 1.665 | 15.959 | ms/op |
| normalize | 1.006 | 32.023 | 468.608 | ms/op |
| aggregate_5m | 0.0754 | 1.359 | 21.197 | ms/op |
| lookup_100k | 6.628 | 29.238 | 99.766 | ms/100k lookups |
| csv_write | 4.818 | 39.860 | 390.311 | ms/file |
| csv_read_validate | 5.156 | 62.401 | 610.182 | ms/file |

### 3.3 `OCHART_GPU_TESTS=1 cargo xtask test-ui` (headless suites + opt-in GPU smoke)

```powershell
$env:OCHART_GPU_TESTS = "1"
cargo xtask test-ui
```

**Result: exit code 0.** The headless renderer/UI/engine/app suites passed again (`xtask test-ui: headless suites passed`), and the opt-in release test ran:

```text
==> opt-in GPU snapshot/smoke test (OCHART_GPU_TESTS=1)
==> cargo test --release --locked -p ochart-gfx-d3d11 --test gpu_smoke -- --ignored --nocapture
adapter: Radeon RX 570 Series | feature_level: 11.1 | sprite_shader_bytes: 1780
readback pixels: clear=[18, 23, 31, 255] solid=[229, 76, 64, 255] textured_inside=[255, 204, 153, 255] clipped_right=[18, 23, 31, 255] clipped_bottom=[18, 23, 31, 255]
texture update probe: [227, 183, 138, 255]
test gpu_smoke_renders_presents_resizes_and_recovers ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.50s
```

This proves D3D11 sprite rendering, readback of solid/textured/clipped quads, in-place texture update, resize and `recover()` on the reference GPU. It is not a real TDR/adapter-removal test, a multi-vendor run or a frame-time benchmark.

### 3.4 Silent installer install / launch / uninstall test (local reference machine)

```powershell
# installer: dist\ochart-0.1.0-beta.1-windows-x64-setup.exe
Start-Process -FilePath $installer -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/SP-',"/DIR=$env:TEMP\ochart-final-install" -Wait
# then, from the install directory:
ochart.exe --version
ochart.exe --smoke --frames 10
Start-Process -FilePath $installDir\unins000.exe -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART' -Wait
```

Results on the local reference machine (not a clean VM):

| Step | Result |
|---|---|
| Silent install to `%TEMP%\ochart-final-install` | Exit code **0**; install directory created; 8 files installed (`ochart.exe` 3,881,472 bytes, `unins000.exe`, `unins000.dat`, `README.md`, `CHANGELOG.md`, `LICENSE.txt`, `LICENSE-APACHE.txt`, `THIRD-PARTY-NOTICES.md`) |
| Installed `ochart.exe --version` | Exit code **0**, output `OChart 0.1.0-beta.1` |
| Installed `ochart.exe --smoke --frames 10` | Exit code **0**, stdout: `OCHART_SMOKE_OK frames=10 size=1440x900 bars=20000 text=DirectWrite elapsed_ms=430` |
| Silent uninstall (`unins000.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART`) | Exit code **0**; install directory removed (`Test-Path` false after uninstall) |
| User data preservation | `%LOCALAPPDATA%\OChart` already existed before the test; a unique sentinel file written there was still present and unchanged after uninstall (silent uninstall kept user data), then the sentinel was removed. Existing user data was not modified |
| Artifact hashes | `Get-FileHash` of the built zip and setup.exe matched both lines in `dist/SHA256SUMS.txt` |

Not covered by this local test: interactive installer/uninstaller UI prompts, Start Menu/desktop shortcut visuals, clean Windows 10 22H2 / Windows 11 VM behaviour, restart-preservation on a clean VM, and the interactive "also remove user data?" prompt (default No). Those remain in section 4.


### 3.5 Beta-hardening verification (2026-12-26, issue #52, worktree `worktrees\52-hardening`, branch `fix/52-beta-hardening`, base `75a4691`)

Environment: reference machine (AMD Ryzen 5 2600 6C/12T, ~12 GB RAM, Windows 10 Pro 22H2 build 19045, Radeon RX 570, shared 1920x1080 desktop at 125% DPI), Rust 1.100.1 `x86_64-pc-windows-gnu`, `CARGO_HOME` on `E:`, GNU `windres` and Inno Setup 6 on `PATH`. Local worktree evidence, not a clean-VM or multi-GPU run.

| Command | Result |
|---|---|
| `cargo xtask check` | **exit 0** (review round): `cargo fmt --all -- --check` clean; `cargo clippy --workspace --all-targets --locked -- -D warnings` clean; `cargo test --workspace --locked` all green (81 test binaries/doctest groups `ok`, **1,068 passed**, 0 failed; app suites include `alerts_flows` 19, `live_feed_flows` 14 (+1 ignored), `headless_flows` 16, `replay_flows` 19, 18 CPU goldens); boundary check `passed (22 packages via cargo metadata + source scan)`; `cargo deny check`: advisories/bans/licenses/sources ok; gitleaks: `no leaks found`; `xtask check: all gates passed` |
| New/lifted tests | `ochart-net` `tests/ws_tests.rs` +3 idle-timeout tests (`read_message_timeout_reports_idle_then_reads_later_messages`, `..._does_not_tear_partially_received_frames`, `..._honours_cancellation_while_idle`); `ochart-platform-windows` lib +2 (`console_attach_is_idempotent_and_preserves_valid_std_handles`, `process_memory_counters_report_current_working_set`); `ochart` lib 24 tests incl. `bench_app::tests` (nearest-rank stats, deterministic pan/zoom events) and CLI `bench_app_defaults_and_options_parse`; `alerts_flows.rs` 14 -> 19; `live_feed_flows.rs` 10 -> 14 plus ignored `live_first_batch_real_venues_timing`; `goldens.rs` waits for async webhook `Valid` before triggering |
| `cargo xtask build` | **exit 0**: release workspace build (`Finished release profile [optimized] target(s) in 1m 43s`) |
| `cargo xtask test-ui` | **exit 0**: headless renderer/UI/engine/app suites passed; opt-in `OCHART_GPU_TESTS=1` `gpu_smoke` not run in this pass (no renderer/backend code changed) |
| `cargo xtask package` | **exit 0** (review round): release rebuild 1m 39 s; `ISCC.exe` built installer; artifacts `dist/ochart-0.1.0-beta.1-windows-x64-portable.zip` **3.94 MiB (4,128,455 bytes)**, `dist/ochart-0.1.0-beta.1-windows-x64-setup.exe` **3.44 MiB (3,609,846 bytes)**, `dist/SHA256SUMS.txt` 219 bytes; packaged smoke exit 0 with stdout `OCHART_SMOKE_OK frames=20 size=1440x900 bars=20000 text=DirectWrite elapsed_ms=567` (`xtask package: packaged smoke test passed`, `xtask package: done`); staged exe PE subsystem 2 |

`dist/SHA256SUMS.txt` from this worktree build (not release artifacts; `dist/` is gitignored):

- `ochart-0.1.0-beta.1-windows-x64-portable.zip`: `175db5b690612736e9f2a40d7705b53a306485ad83f4957b188311069aa5df0e`
- `ochart-0.1.0-beta.1-windows-x64-setup.exe`: `ec4201e05f5d368a6783444096a2524cfb4f21c790b86b7a3c89c429b2cb15e3`

(These hashes/sizes are from the PR #53 review round; the first round built 3.92 MiB / 3.44 MiB artifacts with hashes `bd5240b9...` / `23e7ac0c...`.)

**GUI-subsystem executable, console attach and smoke evidence:**

| Check | Result |
|---|---|
| PE subsystem of `target\release\ochart.exe` | `pe_offset=128 subsystem=2` (Windows GUI) - parsed from the PE optional header at `e_lfanew + 24 + 68` |
| PE subsystem of staged packaged exe | `subsystem=2` |
| `ochart.exe --version` captured through a pipe (`& exe --version \| Out-String`) | `OChart 0.1.0-beta.1`, exit 0 (redirected stdout handle left untouched) |
| `ochart.exe --help` captured through a pipe | first line `ochart - native charting workstation for Windows`, 3,333 chars, exit 0 |
| `ochart.exe --smoke --frames 10` captured through a pipe | `OCHART_SMOKE_OK frames=10 size=1440x900 bars=20000 text=DirectWrite elapsed_ms=436`, exit 0 |
| Direct parent-console print (GUI exe, no inherited std handles) | A helper PowerShell process allocated a console, set its own stdin/stdout/stderr handles to NULL, launched the release `ochart.exe --version`, and then read its console screen buffer: `alloc=True`, child exit code 0, first screen line `OChart 0.1.0-beta.1` (proves `AttachConsole(ATTACH_PARENT_PROCESS)` + `CONOUT$` `SetStdHandle` path; helper script/output stayed in the temp folder) |
| GUI launch with no arguments | `Start-Process target\release\ochart.exe` -> after 2.5 s process alive, `MainWindowTitle=OChart`, non-zero hwnd; no console is attached for empty arguments and the PE subsystem is GUI, so no console window is created; process stopped afterwards |
| Packaged smoke (`cargo xtask package`) | exit 0, stdout marker `OCHART_SMOKE_OK frames=20 size=1440x900 bars=20000 text=DirectWrite elapsed_ms=582` captured through xtask's redirected stdout file |

Caveat: in a non-interactive runner whose PowerShell has no console (stdout is a pipe and `AttachConsole` fails), a bare unpiped `& ochart.exe --version` has nothing to attach to and prints nowhere by design; redirected/pipe capture and a real allocated console were both verified above.

**Benchmark and live-timing evidence recorded on this worktree (full tables and caveats in [docs/benchmarks.md](benchmarks.md) section 5):**

- `ochart --bench-app` (release, real window + D3D11 + full App, 240 measured frames after 30 warm-up, actual client 1920x1055 at 125% DPI, Radeon RX 570, DirectWrite, uncapped Present):
  - Single pane 100,000 bars + SMA/EMA/Bollinger overlays, three runs: frame total p95 **7.254 / 6.528 / 8.030 ms** (budget <= 16.7), max **8.570 / 7.734 / 9.894 ms** (budget <= 50), working set **51.5 / 51.3 / 51.1 MiB** (budget <= 300 MB), cold start **329.4 / 266.7 / 321.3 ms** (budget <= 1.5 s).
  - Four panes x 10,000 bars, two runs: frame total p95 **16.084 / 16.096 ms** (budget <= 20), max 19.041 / 31.463 ms (budget <= 50), working set 34.1 / 34.0 MiB, cold start 249.9 / 304.7 ms.
  - Method caveat: `frame_gpu_submit` is CPU `D3d11Backend::render` + `present` return time; the backend has no per-frame GPU timestamp queries/fences and the final staging readback only forces completion of the final frame. GPU-synced frame-time budget acceptance remains manual/M9.
- Live first-batch history at issue #52 (historical: 500 closed bars; issue #57 reduced the batch to 299 closed bars and supersedes these timings with the cached/uncached latency evidence in [benchmarks.md](benchmarks.md) section 5.2):
  - Mock HTTP+WS (debug test binary, test `live_initial_history_is_small_and_scroll_left_pages_older_bars_until_exhausted` with 700 ms older-page delay): **30.4 ms** (original) / **39.8 ms** (review-round single-threaded re-run) to paint 500 bars, one request `limit=501`, older pages load on left-edge pan (4 pages, viewport preserved, forming kept + SMA recomputed, exhausted probe stops paging). The same test now runs with `LIVE_INITIAL_HISTORY_BARS` = 299 (`limit=300`).
  - Real public endpoints at issue #52 (`$env:OCHART_LIVE_SMOKE="1"; cargo test -p ochart --test live_feed_flows live_first_batch_real_venues_timing -- --ignored --nocapture`, debug test binary, 2026-12-26; counts/timings only): Binance BTCUSDT 1m **421.8 ms** then **81.6 ms** (500 closed + 1 forming, contiguous); Coinbase BTC-USD 1m **1,044.0 ms** then **470.8 ms** (500 closed + 1 forming, contiguous) - both inside the 2.5 s time-to-first-candle budget. The probe now requests 299 closed bars.

**Review round (PR #53 independent review):** all blocking and non-blocking items were fixed in a follow-up commit on the same branch and re-verified:

- **Alert save has zero UI-thread DNS/file/DPAPI work:** `save_alert_editor` no longer calls the production `DpapiSecretStore::contains` (the injected `RecordingSecretStore` now records `contains`/`store`/`remove` with thread ids; tests assert validator + every secret-store op run off the UI thread with `BlockingProbe` violations 0). The worker validates the URL, then stores a new secret or checks `contains(secret_id)` (missing blob -> sanitized disabled-webhook failure, nothing stored), and results carry a per-rule save-generation token so stale results from an earlier save/edit or a deleted rule are dropped silently. Save-worker shutdown waits at most `SAVE_WORKER_SHUTDOWN_WAIT_MS` = 500 ms and detaches a blocked DNS lookup; a test proves `App::shutdown` returns in < 3 s while a validator is blocked.
- **`// SAFETY:` comments** added to the two new `unsafe` blocks in `crates/ochart-platform-windows/src/tests.rs`; new `unsafe` blocks in `console.rs`/`process.rs` were re-scanned and all carry `// SAFETY:`.
- **Older-history failures back off** exponentially per pane (2 s, 4 s, 8 s, 16 s, capped 30 s; reset on a successful page or source reset), tested with a mock server returning HTTP 500 for older pages (no request inside cooldown, retry after each backoff, recovery clears the error and the next page is immediate).
- **Extra assertions:** trigger while `Pending` logs `Blocked("webhook validation is pending")`; keepalive test records frame instants (400 ms interval, traffic 240 ms after keepalive #1) and proves the next keepalive arrives a full interval after traffic (timer reset); pagination test establishes a live WS forming bar and an SMA overlay study and asserts both survive/are recomputed correctly after every prepend. `golden_alerts_history` now waits for the async webhook to validate before triggering (previously raced under parallel test load).

| Review-round command | Result |
|---|---|
| `cargo test -p ochart --locked` | **pass**: lib 24, `alerts_flows` 19, `live_feed_flows` 14 + 1 ignored, `goldens` 19, `headless_flows` 16, `replay_flows` 19, `studies_flows` 8, `uia_flows` 6, `drawing_flows` 6, `export_import_flows` 7, `persistence_phase_b` 5, `crashlog` 4, `build_support` 8; 0 failed |
| `cargo test -p ochart-net -p ochart-platform-windows --locked` | **pass**: ochart-net lib 22 passed + 1 ignored, `http_tests` 18, `ws_tests` 21, `live_smoke` 0 passed + 2 ignored; ochart-platform-windows lib 35 passed + 1 ignored, doctests 2 passed; 0 failed |
| `cargo xtask check` | **exit 0**: 81 test binaries/doctest groups ok, **1,068 passed**, 0 failed; boundary 22 packages; deny ok; no leaks |
| `cargo xtask build` | **exit 0**: release build 1m 43s |
| `cargo xtask package` | **exit 0**: zip 3.94 MiB (4,128,455 bytes) `175db5b6...`, setup 3.44 MiB (3,609,846 bytes) `ec4201e0...`; staged exe PE subsystem 2; packaged smoke exit 0 `OCHART_SMOKE_OK frames=20 size=1440x900 bars=20000 text=DirectWrite elapsed_ms=567` |

### 3.6 QA fresh-clone verification of `c93aed7` (merged upgrade run, issues #54-#58)

QA ran with fresh context on a fresh clone of `https://github.com/finn1262/OChart.git` at `c93aed7` (30 commits, 510 tracked files, clean tree) with an isolated cold `CARGO_TARGET_DIR` outside the repository (`<cargo-target-dir>`); all scripts, logs and screenshots stayed in a separate temp directory outside the repository (`<qa-temp>`). These results are for **`c93aed7` only**; the follow-up fixes from issue #64 (micro-price precision, Chart settings first-Esc/focus, `CARGO_TARGET_DIR` packaging, docs truth pass) ship in a separate follow-up PR and are not part of these recorded numbers.

| Check | Result |
|---|---|
| `cargo xtask check` (cold) | **exit 0**, wall 399.9 s; fmt clean; clippy `--workspace --all-targets --locked -- -D warnings` clean; `cargo test --workspace --locked`: **87 test-result groups, 1,161 passed, 0 failed, 18 ignored**; crate boundary check passed (22 packages); `cargo deny check` advisories/bans/licenses/sources ok; gitleaks `no leaks found` |
| `cargo xtask build` (cold release) | **exit 0**, wall 191.7 s; release `ochart.exe` 4,466,176 bytes, PE subsystem 2 (Windows GUI) |
| `cargo xtask test-ui` | **exit 0**, wall 70.3 s; headless renderer/UI/engine/app suites passed; GPU smoke opt-in (not run in this pass) |
| Release CLI/smoke | `--version` -> `OChart 0.1.0-beta.1`; `--help` exit 0; `--smoke --frames 20 --screenshot ...` exit 0 with `OCHART_SMOKE_OK frames=20 size=1440x900 bars=20000 text=DirectWrite elapsed_ms=545`; screenshot inspected (top bar/Chart settings icon, left rail, 20k-bar chart, right price scale with last-price tag 5,547.93 + countdown 01:00, right watchlist, status strip OHLC) |
| App goldens | `goldens` test: **23 passed** (22 committed CPU PNG goldens + existence check); all 14 `docs/images` mirrors SHA-256 identical to the goldens; `app-shell.png` is the real GPU smoke hero |
| `cargo xtask package --skip-smoke` with `CARGO_TARGET_DIR` | **exit 1** - defect D-1: release exe built into `CARGO_TARGET_DIR` but `xtask/src/package.rs` looked in `root/target` (fixed in follow-up #64) |
| `cargo xtask package --skip-smoke` with default target + `ISCC` | **exit 0**, wall 191.3 s; portable zip **4.39 MiB (4,606,812 bytes)**, setup **3.55 MiB (3,727,388 bytes)**, `SHA256SUMS.txt` 219 bytes; packaged-exe smoke skipped by `--skip-smoke` (direct release `--smoke` passed above) |
| Opt-in adapters live smoke | `OCHART_LIVE_SMOKE=1 cargo test -p ochart-adapters --test live_smoke -- --ignored --nocapture --test-threads=1`: **8 passed, 0 failed**, 56.3 s; 7 per-venue smoke tests + `live_symbol_discovery_all_venues` listing **5,481 symbols** (Binance 1,200, Bybit 467, OKX 1,260, Coinbase 899, Kraken 1,240, Hyperliquid 177, Deribit 238; 8 defaults each, 6 for Deribit; fetch 284-3,186 ms; non-default PEPE-like symbol loaded per venue; server-time skews < 2 min) |
| Opt-in live latency probes | `real_venues_first_paint_latency`: **1 passed**, 10.00 s - uncached first paint 226.2-988.2 ms (all <= 2 s), cached disk-restart 3.5-8.1 ms, reached `LIVE` 266.6-1,317.5 ms; `live_first_batch_real_venues_timing`: **1 passed**, 1.94 s (Binance 421.2/75.4 ms, Coinbase 969.7/469.4 ms); mock `live_latency_flows` 5 passed + 1 ignored; `live_feed_flows` 16 passed + 1 ignored; `drawing_delete_flows` 7; `chart_ui_flows` 10; `symbol_catalog_flows` 9 |
| Running release app (Direct3D 11 window, isolated `LOCALAPPDATA`, UIAutomation + Win32 input, screenshots) | Demo shell/countdown/status/Chart settings: all sections visible, instant apply/persist/reload/reset, gradient + custom colours real GPU frame, last-price tag 5,547.93 with countdown. Drawings: Rectangle create, Select handles, Delete/Backspace + undo/redo, right-click context menu Delete and Remove all (empty canvas only Remove all), suppression while typing in search, persistence across restart and delete-after-restart. Live: BINANCE `BTCUSDT` LIVE with real OHLC/axis/cache files; search `PEPEUSDT` loaded candles/LIVE/tag `0.00000391` and cache, restarted LIVE - but header/status OHLC showed `0.0000` and price-axis ticks `0` (defect D-2). Chart settings opened via UIA Invoke: first Esc left the dialog open because focus was the Grid colour edit, second Esc closed (defect D-3). |
| Stability | `alerts_flows` 5/5 reruns green (noted pre-existing `Some(Valid)`/`Some(Pending)` race did not reproduce); `live_feed_flows` 3/3 green; `live_latency_flows` 3/3 green |

QA found no blocking defect in the five features and recorded these non-blocking follow-ups, all fixed in issue #64: **D-1** package ignored `CARGO_TARGET_DIR`; **D-2** micro-priced tickers showed zero OHLC/axis ticks; **D-3** Chart settings first Esc did not close after the UIA Focus+Invoke sequence; **D-4** stale `ui_shell.rs` path in `docs/accessibility.md`; **D-5** closed issues #10-#12/#28 described as open; **D-6** stale status headers and small doc omissions. Workspace-root planning docs are local-only and updated separately by the orchestrator.

## 4. Manual checks before public beta/v1.0 (not yet run / blocked)

These cannot run in `cargo xtask verify` and are **not claimed**; they remain open and must be recorded in the release PR/issue before a public beta/v1.0 and any tag or GitHub release. The local silent installer test in section 3.4 is reference-machine evidence only and does not satisfy the clean-VM checks.

| Check | Status | What is required |
|---|---|---|
| Clean Windows 10 22H2 and Windows 11 x64 VM installer run | **Not run** | Installer reaches a working demo chart in <= 2 minutes; restart preserves workspace (theme, watchlist, layouts, panes, studies, drawings, settings); no leftover temp files; record VM image/build and evidence |
| Clean-VM portable zip | **Not run** | Extract and run `ochart.exe` on clean Win10/Win11 VMs without installation or extra runtime; `ochart --smoke --frames 20` passes |
| Clean-VM uninstall + interactive data-removal prompt | **Not run** (silent reference-machine test in section 3.4 passed) | Program files removed; `%LOCALAPPDATA%\OChart` kept by default; interactive prompt offers (default No) to delete data; silent uninstall keeps data |
| Release artifact hash/resource spot-check | **Not run on a clean VM** (local `SHA256SUMS.txt` generated by package; installed `--version` verified in 3.4) | `Get-FileHash` of downloaded zip/installer matches `SHA256SUMS.txt`; `ochart.exe` properties show FileVersion/ProductVersion `0.1.0-beta.1`, OChart icon and embedded manifest (per-monitor DPI v2, Win10/11 supportedOS); About shows `OChart 0.1.0-beta.1` |
| Keyboard-only manual walkthrough | **Not run** | Run all core flows without a mouse (palette, Settings, Import, studies, drawings, alerts editor/History, replay start/bar/keys, workspace export/import, live venue/symbol pickers). Headless coverage exists (`docs/accessibility.md` section 8) |
| Manual UIA inspection (Accessibility Insights / Inspect / Narrator) | **Not run** | Inspect the running app window: names/roles of top bar, watchlist rows, Settings/Alerts/Studies/Export controls; Invoke a button, toggle alert sound, SetValue in symbol search, Select a watchlist row/Alerts History tab, Focus a control. Bridge-level external check and headless `uia_flows` passed; app-level manual pass is open (`docs/uia.md` section 5.1) |
| High-contrast, reduced-motion, focus and grayscale manual audits | **Not run** | Run the app under Windows high contrast / built-in HC themes, toggle Reduce motion, audit focus ring visibility/scroll edges, review goldens/grayscale states (`docs/accessibility.md` section 8); HC Light/system mapping remain follow-ups |
| Manual crash-log inspection | **Not run** | Trigger or inspect local `logs\crash-*.log` / `errors.log` and confirm no secrets, webhook URLs, command line, environment or market data; automated `crashlog.rs` tests cover redaction only |
| 1-hour live venue soak per wave-1 venue | **Not run** | One hour on each of Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit: reconnect after network drop (now including REST gap refetch), keepalive text observed by the venue, stale/delayed transitions, no duplicate/missing closed bars, rate-limit behaviour. Automated tests use local mock HTTP/WebSocket servers only (keepalive, gap heal and scroll-left pagination covered there in #52); opt-in smoke passed (docs/adapters.md section 7) and a one-shot real first-batch timing probe for Binance/Coinbase (500 bars at #52, 299 since #57) is recorded in section 3.5 |
| Multi-vendor GPU / DPI / multi-monitor matrix | **Not run** | At least two GPU vendors (AMD/NVIDIA/Intel), 100/125/150/200% DPI, mixed-DPI multi-monitor, 60 Hz and 120/144 Hz displays, device-lost recovery on real hardware; local packaged GPU smoke and `OCHART_GPU_TESTS=1` only exercised the reference machine |
| Release-budget acceptance / remaining measurements | **Partially measured (#52), acceptance not signed off** | Section 3.5 and [benchmarks.md](benchmarks.md) section 5 now record real-window `--bench-app` numbers (single-pane 100k + 3 overlays and 4-pane x 10k CPU frame build + D3D11 submission/Present return, working set, cold start, final GPU readback; 1920x1055 at 125% DPI) and live first-batch latency on a mock and on Binance/Coinbase. Still open: GPU-synced per-frame GPU time on a clean 1920x1080 100%-DPI desktop and multi-vendor GPUs, live bar-to-paint p95 <= 16.7 ms, 8-hour leak check, clean-install-to-first-chart timing and owner acceptance of the budgets. |
| M9 public beta evidence | **Not started** | Public beta for at least 2 weeks with at least 5 external reports (issues/discussions), or explicit owner risk acceptance; triage and fix P0/P1 plus top P2; test upgrades from beta workspaces |
| Owner release approval, tag and publication | **Not done** | Owner-gated after the above; create tag, GitHub prerelease with installer, portable zip and `SHA256SUMS.txt`, then confirm assets/checksums on the release page |

## 5. Known gaps

| Item | State |
|---|---|
| Clean Windows 10/11 VM, restore/upgrade, interactive uninstall checks | Open manual release checks (section 4); local silent installer test is recorded in section 3.4 |
| Live-venue real-endpoint 1-hour soak and real GPU/DPI matrix | Open manual checks (section 4); automated live-feed/mock-server and opt-in smoke evidence is in the repo |
| Manual Narrator/Inspect walkthrough, focus/grayscale/reduced-motion/HC audits | Open (section 4); headless UIA wiring, 22 app CPU goldens (23 golden tests) and contrast unit tests pass |
| App UX follow-ups | Keyboard chart crosshair navigation, in-app shortcuts screen, per-drawing style editor, arbitrary saved layouts, study visibility toggles, own-pane title formatting; UIA lacks RangeValue/ExpandCollapse/Selection-container/Scroll/Text patterns and live-region events; HC Light/system high-contrast mapping and automatic OS reduced-motion following are not wired; crash logs are text-only (no optional minidump writer); alert rules/state/secrets are not transferred by Export workspace; replay is active-pane only with no drag scrubber; PNG export uses the CPU bitmap rasterizer; imported datasets do not yet populate the workspace datasets list; 100k-row import progress reporting is not implemented |
| Alerts delivery semantics | At-most-once per trigger across crashes (bounded in-process retries only; no persisted retry queue); webhook URLs are stored on the rule, so avoid tokens in query strings |
| Live venue fast-follows | Wave-2 venues, Polymarket/Kalshi and daily FX reference were tracked as issues #10-#12; GitHub shows #10-#12 (and #28) closed as completed on 2026-12-26 and they are not part of M0-M8 or the #59-#63 upgrade run (no wave-2 venue or daily FX code is implemented here; re-open or re-scope before starting that work) |
| Real venue data in the gate | Never; all regular tests are deterministic/synthetic/local mock servers; live smoke tests are opt-in and ignored by default |
| README/docs captures | Refreshed for issue #58 under [docs/images/](images): a fresh real GPU smoke hero (`app-shell.png`, 1440x900 physical on a 125%-DPI desktop) plus 14 CPU golden copies (including the new Chart settings dialog, custom chart style and compact 1024x640 layout). The dialog and custom style captures are deterministic CPU goldens, not running-app GPU shots; a manual GPU capture pass and the Narrator/UIA pass remain manual checks (section 4) |
| Golden visual regression in CI | Goldens are CPU renders compared in `cargo test -p ochart --test goldens` (WIC PNG decode); they run in CI via `cargo xtask check`; the GPU `--smoke` run is local (`cargo xtask package`) and opt-in `test-ui` |
