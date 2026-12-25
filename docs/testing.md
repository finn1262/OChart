# Testing and release verification

> **Status (2026-12-26, final merged M0-M8 tree; workspace version `0.1.0-beta.1`, not tagged or released):** local reference-machine verification passed on the merged tree. `cargo xtask verify` (check + build + test-ui + package incl. the packaged GPU smoke run), `cargo xtask bench` (full 10k/100k/1M fixture harness), `OCHART_GPU_TESTS=1 cargo xtask test-ui` (adds the Direct3D 11 GPU smoke test) and a local silent installer install/uninstall test are recorded in section 3. **No git tag or GitHub release has been published**; the manual and blocked checks in section 4 - clean Windows 10 22H2 / Windows 11 VMs, multi-vendor GPU and DPI matrix, manual Narrator/Accessibility Insights/keyboard-only pass, 1-hour per-venue live soak, manual crash-log inspection, release-budget acceptance and the M9 public beta - have **not** been run and remain open before public beta/v1.0/publication (owner-gated).

All commands run from the repository root in PowerShell with the pinned toolchain (Rust 1.100.1, host `x86_64-pc-windows-gnu`) and a GNU toolchain (`gcc`/`ld`/`windres`) on `PATH`. `cargo xtask` is a cargo alias for `cargo run --package xtask --`.

```powershell
$env:CARGO_HOME = "E:\cargo-home"   # keep caches/build output off small system drives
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

- **ochart-core / ochart-data / ochart-storage / ochart-alerts / ochart-adapters / ochart-net:** unit, golden-reference and property-style tests using synthetic data and local mock servers; storage crash-injection and corruption suites; SSRF validation, signing and redaction tests; FIPS/RFC crypto vectors. Live venue smoke tests are opt-in and ignored by default.
- **ochart-indicators:** golden vectors against the independent Python reference (`scripts/reference_indicators.py`), incremental-vs-batch parity, property tests with a deterministic PRNG, incremental performance guard and the deterministic compute swarm benchmark.
- **ochart-engine / ochart-replay / ochart-render / ochart-text / ochart-platform / ochart-platform-windows:** CPU-rasterizer golden snapshots, interaction state machines, layout/caret geometry, rollback and prefix-stability tests, replay scheduler determinism, UIA contract/bridge unit tests and the opt-in GPU smoke test.
- **ochart-ui:** headless toolkit tests (`tests/interaction.rs`, `overlays.rs`, `text_input.rs`, `regressions.rs`) and CPU-rendered goldens (shell in dark/light/high-contrast, modal, palette, menu, dropdown, tooltip, toast, tabs, virtual list); theme contrast unit tests.
- **ochart app (Phase A shell #44, Phase B1 #23 part 2a, Phase B2 #23 part 2b, UIA wiring #48/#50):** unit tests in `apps/ochart/src/` (CLI, fetch, spike-a, feed, commands, state, prefs, UIA dispatch tree, crash-log formatting/redaction); `apps/ochart/tests/headless_flows.rs` drives the real `App` headless with synthetic `InputEvent`s (16 tests: demo startup, background worker ticks, symbol search and timeframe switching, layouts/pane activation, chart wheel zoom/drag pan/crosshair/zoom commands, dialogs/palette/theme/settings persistence, watchlist add/remove/undo, undo/redo past 100 edits, recovery banner + corrupt quarantine, the off-UI-thread `BlockingProbe`, explicit feed states, import dialog on the worker, native-browse injection + import cancel, keyboard focus/shortcuts/Esc, drawing placement/selection/delete/hide/lock, layout+pane+settings restore). Phase B suites:
  - `drawing_flows.rs` (6), `studies_flows.rs` (8), `export_import_flows.rs` (7), `persistence_phase_b.rs` (5), `crashlog.rs` (4: log formatting, credential/path redaction, collision-safe file naming, error-log append).
  - `alerts_flows.rs` (14): DPAPI secret store roundtrip/ciphertext, rule editor create/edit/invalid/toggle/delete, closed-bar-only trigger + forming never triggers, once/re-arm vs every crossing, missed policy ignore/evaluate, DPAPI secret absent from workspace/logs/UI, local `TcpListener` webhook receiving exactly one signed delivery per eligible bar with HMAC verification, restart dedupe + no re-delivery, retry attempts in the redacted log, SSRF opt-in block, notification center/toast/native+beep switches, alert level line alert-colour pixels and muted disabled line/tag, worker probe counters, corrupt + oversized state quarantine, masked webhook-secret input with redacted `Debug` and no plaintext in semantics/UIA/display list.
  - `replay_flows.rs` (19): 10k-bar deterministic controller across speeds/pause/resume/stalls, buffering at low availability, start modes/jump inputs and impossible-date rejection, replay bar controls/keys/auto-pause, no-lookahead canary for chart + studies + sandbox alerts, source-reset lock matrix while paused and playing (venue, symbol, watchlist click, timeframe, dataset open), undo/redo ending replay cleanly (paused/playing + view-change undo), workspace import ending replay before apply, sandboxed replay alerts with no persisted state/notifications/webhooks while live evaluation still delivers after exit, live updates buffered and applied on exit, drawings visible, forming hidden/restored, `REPLAY` chip only on the replaying pane + level lines on matching panes.
  - `live_feed_flows.rs` (10) against local mock HTTP + WebSocket servers: history load + forming/closed replacement once, reconnect healing without duplicates, malformed messages ignored/logged, cancel on source change, per-pane error isolation, stale/delayed via injected clock, venue metadata in About + symbol picker, 1000-row watchlist virtualization budget, reconnect exhaustion -> OFFLINE with header Retry -> healed LIVE without duplicates, same-venue re-selection retrying an OFFLINE feed.
  - `uia_flows.rs` (6): semantics -> `UiaTree` projection incl. description propagation, Invoke, SetValue/Toggle, Select on tabs + watchlist rows, Focus/rejection, allocation-free virtual-list item index lookup beyond 5000 with a cap.
  - `apps/ochart/tests/goldens.rs` compares **18** committed CPU goldens (decoded through WIC): `shell_dark`, `shell_light`, `shell_high_contrast`, `command_palette`, `settings_modal`, `import_dialog`, `layout_four_panes`, `pane_error_state`, `drawing_tool_and_selection`, `drawing_fib_measure_handles`, `studies_pane_legend`, `study_settings_modal`, `export_dialog`, `alerts_editor`, `alerts_history`, `notification_center`, `replay_active`, `live_feed_error_state`. `apps/ochart/tests/build_support.rs` covers the pure resource-planning helpers of `build.rs` (5 integration tests + 3 helper tests = 8). Regenerate goldens intentionally with `OCHART_BLESS_GOLDENS=1 cargo test -p ochart --test goldens` and inspect every changed PNG.
- **SDK examples:** `cargo test -p example-adapter` (8 tests: strict CSV parsing, closed-bar emission, cutoffs, caps, complete-bucket UTC aggregation for every timeframe) and `cargo test -p example-indicator` (9 tests: descriptor shape, hand-computed ROC values in both modes, warmup, empty input, zero-base case in percent mode, zero-base absolute change, invalid settings, no future-bar reads).
- **xtask:** unit tests for the crate-boundary rules, fixture generator, benchmark harness and packaging primitives (CRC-32, SHA-256 FIPS vectors, zip structure, version formatting).

## 2. `cargo xtask package`

```powershell
cargo xtask package [--skip-smoke]
```

What it does, in order:

1. Runs `cargo build --release --locked -p ochart` with `OCHART_REQUIRE_RESOURCES=1` (a missing or failing `windres`, or a non-Windows-GNU target, fails packaging instead of producing a resource-less executable) and verifies `target/release/ochart.exe`.
2. Stages the portable folder under `target/package/ochart-<version>-windows-x64-portable/`: `ochart.exe`, `README.md`, `CHANGELOG.md`, `LICENSE`, `LICENSE-APACHE`, `THIRD-PARTY-NOTICES.md` (copied from `docs/third-party-notices.md`).
3. Writes `dist/ochart-<version>-windows-x64-portable.zip` with the standard library only (stored entries, CRC-32, fixed DOS timestamp for reproducible archives). The zip must stay within the **30 MiB** release budget or packaging fails.
4. Compiles `packaging/ochart.iss` with **Inno Setup 6** (`ISCC.exe`) to `dist/ochart-<version>-windows-x64-setup.exe`: per-user install to `{localappdata}\Programs\OChart` (or a custom `/DIR=`), no admin rights, Start Menu shortcut (`{userprograms}\OChart\OChart`), optional desktop icon, uninstaller that keeps user data in `{localappdata}\OChart` by default (interactive uninstall asks once before deleting it; silent uninstall never deletes it). `ISCC` is resolved from the `ISCC` environment variable, `%ProgramFiles(x86)%\Inno Setup 6`, `%ProgramFiles%\Inno Setup 6`, `%LOCALAPPDATA%\Programs\Inno Setup 6` or `PATH`.
5. Writes `dist/SHA256SUMS.txt` with `<sha256>  <file name>` lines for the zip and the installer (own SHA-256 implementation, FIPS vectors tested).
6. Unless `--skip-smoke` is given, runs the **packaged-executable smoke test**: launches the staged portable `ochart.exe` (the exact file that goes into the zip) with `ochart.exe --smoke --frames 20`, expecting **exit code 0** within 120 s and a line on **stdout** that contains `OCHART_SMOKE_OK`. `--smoke` opens the real Win32 window with the Direct3D 11 backend, waits for deterministic demo data, renders the frames (optional `--screenshot <png>` saves the last frame), prints `OCHART_SMOKE_OK frames=20 size=<W>x<H> bars=<n> text=<backend> elapsed_ms=<n>` and exits 0; it uses a temporary workspace and makes no network connection. The smoke run needs a desktop session with a working Direct3D 11 device; on failure the command prints exit status and stdout/stderr previews and exits non-zero. `--skip-smoke` skips only this smoke run (development convenience; release evidence uses the default run).

Generated artifacts live in `dist/` (gitignored) and must never be committed. `dist/SHA256SUMS.txt` is the checksum file published with a release. Release tags, GitHub releases and publishing assets remain owner-gated.

## 3. Final local reference-machine verification (2026-12-26)

Environment: merged `main` at commit `842376e` (work branch `feat/27-final-docs-verify`), reference machine (AMD Ryzen 5 2600 6C/12T, 12 GB RAM, Windows 10 Pro 22H2 build 19045, Radeon RX 570), Rust 1.100.1 `x86_64-pc-windows-gnu`, `CARGO_HOME` on `E:`, GNU `windres` and Inno Setup 6 on `PATH`. Logs/artifacts were kept in a temporary folder outside the repository and are not committed. This is **local reference-machine evidence**, not a clean-VM or multi-GPU certification.

### 3.1 `cargo xtask verify` (check + build + test-ui + package)

```powershell
$env:CARGO_HOME = "E:\cargo-home"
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
Start-Process -FilePath $installer -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/SP-','/DIR=E:\temp-opencode\ochart-final-install' -Wait
# then, from the install directory:
ochart.exe --version
ochart.exe --smoke --frames 10
Start-Process -FilePath $installDir\unins000.exe -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART' -Wait
```

Results on the local reference machine (not a clean VM):

| Step | Result |
|---|---|
| Silent install to `E:\temp-opencode\ochart-final-install` | Exit code **0**; install directory created; 8 files installed (`ochart.exe` 3,881,472 bytes, `unins000.exe`, `unins000.dat`, `README.md`, `CHANGELOG.md`, `LICENSE.txt`, `LICENSE-APACHE.txt`, `THIRD-PARTY-NOTICES.md`) |
| Installed `ochart.exe --version` | Exit code **0**, output `OChart 0.1.0-beta.1` |
| Installed `ochart.exe --smoke --frames 10` | Exit code **0**, stdout: `OCHART_SMOKE_OK frames=10 size=1440x900 bars=20000 text=DirectWrite elapsed_ms=430` |
| Silent uninstall (`unins000.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART`) | Exit code **0**; install directory removed (`Test-Path` false after uninstall) |
| User data preservation | `%LOCALAPPDATA%\OChart` already existed before the test; a unique sentinel file written there was still present and unchanged after uninstall (silent uninstall kept user data), then the sentinel was removed. Existing user data was not modified |
| Artifact hashes | `Get-FileHash` of the built zip and setup.exe matched both lines in `dist/SHA256SUMS.txt` |

Not covered by this local test: interactive installer/uninstaller UI prompts, Start Menu/desktop shortcut visuals, clean Windows 10 22H2 / Windows 11 VM behaviour, restart-preservation on a clean VM, and the interactive "also remove user data?" prompt (default No). Those remain in section 4.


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
| 1-hour live venue soak per wave-1 venue | **Not run** | One hour on each of Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid, Deribit: reconnect after network drop, stale/delayed transitions, no duplicate/missing closed bars, rate-limit behaviour. Automated tests use local mock HTTP/WebSocket servers only; opt-in smoke passed (docs/adapters.md section 7) |
| Multi-vendor GPU / DPI / multi-monitor matrix | **Not run** | At least two GPU vendors (AMD/NVIDIA/Intel), 100/125/150/200% DPI, mixed-DPI multi-monitor, 60 Hz and 120/144 Hz displays, device-lost recovery on real hardware; local packaged GPU smoke and `OCHART_GPU_TESTS=1` only exercised the reference machine |
| Release-budget acceptance / remaining measurements | **Not done** | Re-run and record app-level budgets not covered by benchmark harnesses: GPU pan/zoom frame time p95 (single and 4-pane), live bar-to-paint, cold start to interactive, time to first candle from network, working-set memory, 8-hour leak check. Recorded numbers are in [benchmarks.md](benchmarks.md) |
| M9 public beta evidence | **Not started** | Public beta for at least 2 weeks with at least 5 external reports (issues/discussions), or explicit owner risk acceptance; triage and fix P0/P1 plus top P2; test upgrades from beta workspaces |
| Owner release approval, tag and publication | **Not done** | Owner-gated after the above; create tag, GitHub prerelease with installer, portable zip and `SHA256SUMS.txt`, then confirm assets/checksums on the release page |

## 5. Known gaps

| Item | State |
|---|---|
| Clean Windows 10/11 VM, restore/upgrade, interactive uninstall checks | Open manual release checks (section 4); local silent installer test is recorded in section 3.4 |
| Live-venue real-endpoint 1-hour soak and real GPU/DPI matrix | Open manual checks (section 4); automated live-feed/mock-server and opt-in smoke evidence is in the repo |
| Manual Narrator/Inspect walkthrough, focus/grayscale/reduced-motion/HC audits | Open (section 4); headless UIA wiring, 18 goldens and contrast unit tests pass |
| App UX follow-ups | Keyboard chart crosshair navigation, in-app shortcuts screen, per-drawing style editor, arbitrary saved layouts, study visibility toggles, own-pane title formatting; UIA lacks RangeValue/ExpandCollapse/Selection-container/Scroll/Text patterns and live-region events; HC Light/system high-contrast mapping and automatic OS reduced-motion following are not wired; crash logs are text-only (no optional minidump writer); alert rules/state/secrets are not transferred by Export workspace; replay is active-pane only with no drag scrubber; PNG export uses the CPU bitmap rasterizer; imported datasets do not yet populate the workspace datasets list; 100k-row import progress reporting is not implemented |
| Alerts delivery semantics | At-most-once per trigger across crashes (bounded in-process retries only; no persisted retry queue); webhook URLs are stored on the rule, so avoid tokens in query strings |
| Live venue fast-follows | Wave-2 venues, Polymarket/Kalshi and daily FX reference remain tracked issues (#10-#12), outside M8 |
| Real venue data in the gate | Never; all regular tests are deterministic/synthetic/local mock servers; live smoke tests are opt-in and ignored by default |
| README/docs captures | Added in this pass under [docs/images/](images) (one real GPU smoke frame + CPU goldens); no screenshots are deferred |
| Golden visual regression in CI | Goldens are CPU renders compared in `cargo test -p ochart --test goldens` (WIC PNG decode); they run in CI via `cargo xtask check`; the GPU `--smoke` run is local (`cargo xtask package`) and opt-in `test-ui` |
