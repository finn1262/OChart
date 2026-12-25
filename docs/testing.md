# Testing and release verification

> **Status (2026-12-26, `0.1.0-beta.1` development branch):** `cargo xtask check`, `cargo xtask build`, `cargo xtask test-ui`, `cargo xtask package` (including the packaged-executable GPU smoke run via `ochart.exe --smoke --frames 20`) and `cargo xtask package --skip-smoke` work on the merged tree. `cargo xtask test-ui` now runs the real headless renderer/UI/engine/app snapshot and interaction suites on the CPU reference rasterizer (`ochart-render`, `ochart-ui`, `ochart-engine`, `ochart`); setting `OCHART_GPU_TESTS=1` additionally runs the opt-in Direct3D 11 GPU smoke test. Issue #27 stays open until the remaining M8 release checks below are recorded and the owner approves publication; no version has been tagged or released.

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
cargo xtask verify                  # check + build + test-ui + package
```

## 1. What each gate covers

| Gate | Contents |
|---|---|
| `cargo xtask check` | `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings` (with `missing_docs`, so every public item needs rustdoc); `cargo test --workspace --locked`; `xtask::boundary` (`cargo metadata` dependency rules + source scan for `unsafe` and platform tokens); `cargo deny check` (licenses, advisories, yanked, bans, sources); `gitleaks detect` over the worktree |
| `cargo xtask build` | `cargo build --workspace --release --locked` (LTO thin, `codegen-units = 1`, symbols stripped, `panic = "abort"`). `apps/ochart/build.rs` (helpers in `build_support.rs`, tested under `cargo test -p ochart`) compiles `packaging/ochart.ico`, `packaging/ochart.manifest` and a `VERSIONINFO` block with `windres` and links them into `ochart.exe`; if `windres` is unavailable the plain workspace build skips the resource step with a cargo warning (and re-runs once `WINDRES`/`PATH` changes) |
| `cargo xtask fixtures` | writes or verifies (`--check`) deterministic synthetic benchmark fixtures |
| `cargo xtask bench` | release-mode benchmark harness on deterministic fixtures ([benchmarks.md](benchmarks.md)) |
| `cargo xtask package` | described in section 2 |
| CI | `.github/workflows/ci.yml` (Windows) runs `cargo xtask check` and `cargo xtask build` on pushes and pull requests; the GPU smoke run and installer packaging run locally in `cargo xtask package` |

Test suites live next to the code they cover. Highlights:

- **ochart-core / ochart-data / ochart-storage / ochart-alerts / ochart-adapters / ochart-net:** unit, golden-reference and property-style tests using synthetic data and local mock servers; storage crash-injection and corruption suites; SSRF validation, signing and redaction tests; FIPS/RFC crypto vectors. Live venue smoke tests are opt-in and ignored by default.
- **ochart-indicators:** golden vectors against the independent Python reference (`scripts/reference_indicators.py`), incremental-vs-batch parity, property tests with a deterministic PRNG and the deterministic compute swarm.
- **ochart-engine / ochart-replay / ochart-render / ochart-text / ochart-platform:** CPU-rasterizer golden snapshots, interaction state machines, layout/caret geometry, rollback and prefix-stability tests.
- **ochart-ui:** headless toolkit tests (`tests/interaction.rs`, `overlays.rs`, `text_input.rs`, `regressions.rs`) and CPU-rendered goldens (`tests/goldens/*.png`: shell in dark/light/high-contrast, modal, palette, menu, dropdown, tooltip, toast, tabs, virtual list); theme contrast unit tests.
- **ochart app (Phase A shell #44, Phase B1 #23 part 2a, Phase B2 #23 part 2b):** unit tests in `apps/ochart/src/` (CLI, fetch, spike-a, feed, commands, state, prefs); `apps/ochart/tests/headless_flows.rs` drives the real `App` headless with synthetic `InputEvent`s — demo startup, background worker ticks, symbol search and timeframe switching, layouts/pane activation, chart wheel zoom/drag pan/crosshair/zoom commands, dialogs/palette/theme/settings persistence, watchlist add/remove/undo, undo/redo past 100 edits, recovery banner + corrupt quarantine, the off-UI-thread `BlockingProbe`, explicit feed states, import dialog on the worker, native-browse injection + import cancel, keyboard focus/shortcuts/Esc, drawing placement/selection/delete/hide/lock, and layout+pane+settings restore. Phase B suites: `drawing_flows.rs`, `studies_flows.rs`, `export_import_flows.rs`, `persistence_phase_b.rs`, **`alerts_flows.rs`** (14 tests: DPAPI secret store roundtrip/ciphertext, rule editor create/edit/invalid/toggle/delete, closed-bar-only trigger + forming never triggers, once/re-arm vs every crossing, missed policy ignore/evaluate, DPAPI secret absent from workspace/logs/UI, local `TcpListener` webhook receiving exactly one signed delivery per eligible bar with HMAC verification, restart dedupe + no re-delivery, retry attempts in the redacted log, SSRF opt-in block, notification center/toast/native+beep switches, alert level line alert-colour pixels and muted disabled line/tag, worker probe counters, corrupt + oversized state quarantine, masked webhook-secret input with redacted `Debug` and no plaintext in semantics/UIA/display list), **`replay_flows.rs`** (19 tests: 10k-bar deterministic controller across speeds/pause/resume/stalls, buffering at low availability, start modes/jump inputs and impossible-date rejection, replay bar controls/keys/auto-pause, no-lookahead canary for chart + studies + sandbox alerts, source-reset lock matrix while paused and playing (venue, symbol, watchlist click, timeframe, dataset open), undo/redo ending replay cleanly (paused/playing + view-change undo), workspace import ending replay before apply, sandboxed replay alerts with no persisted state/notifications/webhooks while live evaluation still delivers after exit, live updates buffered and applied on exit, drawings visible, forming hidden/restored, REPLAY chip only on the replaying pane + level lines on matching panes), **`live_feed_flows.rs`** (10 tests against local mock HTTP + WebSocket servers: history load + forming/closed replacement once, reconnect healing without duplicates, malformed messages ignored/logged, cancel on source change, per-pane error isolation, stale/delayed via injected clock, venue metadata in About + symbol picker, 1000-row watchlist virtualization budget, reconnect exhaustion -> OFFLINE with header Retry -> healed LIVE without duplicates, same-venue re-selection retrying an OFFLINE feed), **`uia_flows.rs`** (6 tests: semantics → `UiaTree` projection incl. description propagation, Invoke, SetValue/Toggle, Select on tabs + watchlist rows, Focus/rejection, allocation-free virtual-list item index lookup beyond 5000 with cap). `apps/ochart/tests/goldens.rs` compares **18** committed CPU goldens (decoded through WIC): `shell_dark`, `shell_light`, `shell_high_contrast`, `command_palette`, `settings_modal`, `import_dialog`, `layout_four_panes`, `pane_error_state`, `drawing_tool_and_selection`, `drawing_fib_measure_handles`, `studies_pane_legend`, `study_settings_modal`, `export_dialog`, `alerts_editor`, `alerts_history`, `notification_center`, `replay_active`, `live_feed_error_state`. `apps/ochart/tests/build_support.rs` tests the pure resource-planning helpers of `build.rs` (8 tests, including the three `build_support::tests::*` helpers). Regenerate goldens intentionally with `OCHART_BLESS_GOLDENS=1 cargo test -p ochart --test goldens` and inspect every changed PNG.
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
4. Compiles `packaging/ochart.iss` with **Inno Setup 6** (`ISCC.exe`) to `dist/ochart-<version>-windows-x64-setup.exe`: per-user install to `{localappdata}\Programs\OChart`, no admin rights, Start Menu shortcut (`{userprograms}\OChart\OChart`), optional desktop icon, uninstaller that keeps user data unless the user confirms removal. `ISCC` is resolved from the `ISCC` environment variable, `%ProgramFiles(x86)%\Inno Setup 6`, `%ProgramFiles%\Inno Setup 6`, `%LOCALAPPDATA%\Programs\Inno Setup 6` or `PATH`.
5. Writes `dist/SHA256SUMS.txt` with `<sha256>  <file name>` lines for the zip and the installer (own SHA-256 implementation, FIPS vectors tested).
6. Unless `--skip-smoke` is given, runs the **packaged-executable smoke test**: launches the staged portable `ochart.exe` (the exact file that goes into the zip) with

   ```text
   ochart.exe --smoke --frames 20
   ```

   expecting **exit code 0** within 120 s and a line on **stdout** that contains the marker **`OCHART_SMOKE_OK`**. The Phase A app (#44) implements `--smoke`: it opens the real Win32 window with the Direct3D 11 backend, waits for the deterministic demo data, renders the frames, prints `OCHART_SMOKE_OK frames=20 size=<W>x<H> bars=<n> text=<backend> elapsed_ms=<n>` and exits 0 (optional `--screenshot <png>` saves the last frame). The smoke run therefore needs a desktop session with a working Direct3D 11 device; on failure the command prints the exit status and stdout/stderr previews and exits non-zero. `--skip-smoke` skips only this smoke run (development convenience; release evidence uses the default run).

Generated artifacts live in `dist/` (gitignored) and must never be committed. `dist/SHA256SUMS.txt` is the checksum file published with a release. Release tags, GitHub releases and publishing assets remain owner-gated.

## 3. Manual checks before the beta release

These cannot run in `cargo xtask verify` and are recorded in the release PR/issue:

- Clean Windows 10 22H2 and Windows 11 x64 machine/VM: installer reaches a working demo chart in <= 2 minutes; portable zip runs without installation; restart preserves workspaces (theme, watchlist, layouts, panes, settings); `ochart --smoke --frames 20` passes on the packaged exe.
- Uninstall removes program files and keeps `%LOCALAPPDATA%\OChart` unless the user opts to remove it; silent uninstall keeps data.
- `Get-FileHash` of downloaded zip/installer matches `SHA256SUMS.txt`.
- `ochart.exe` properties show FileVersion/ProductVersion `0.1.0-beta.1`, the OChart icon and the embedded manifest (per-monitor DPI v2, Windows 10/11 supportedOS); About OChart shows `OChart 0.1.0-beta.1`.
- Keyboard-only walkthrough of the Phase A and Phase B flows (alerts editor/history/notification center, replay start/bar/keys, venue + symbol pickers), manual UIA inspection (Accessibility Insights / Narrator against the running app window - the bridge is attached and the tree is projected/pushed, headless `uia_flows` covers dispatch), high-contrast and reduced-motion checks, grayscale audit: see [docs/accessibility.md](accessibility.md#8-verification-checklist-and-status) and [docs/uia.md](uia.md) section 5.1.
- Phase B security checks: DPAPI-backed app `SecretStore` (automated: blob under `secrets/<id>.bin`, plaintext absent from workspace JSON, `alert-state.json`, logs and UI text), webhook signing/SSRF/retry/redaction against a local `TcpListener` server (automated in `alerts_flows`), plus a manual local crash log inspection for secrets/URLs (see [docs/security/threat-model.md](security/threat-model.md)).
- Live venue manual soak: 1 hour on each wave-1 venue (reconnect after network drop, stale/delayed transitions, no duplicate/missing closed bars). Automated CI uses local mock HTTP/WebSocket servers only and never contacts real venues.
- Release benchmark re-run on the release build against every budget in the plan (current evidence: [docs/benchmarks.md](benchmarks.md), [docs/engine.md](engine.md), [docs/studies.md](studies.md), ADR 0002).
- Real GPU smoke on at least two GPU vendors and 100/125/150/200% DPI (M9 compatibility matrix), plus device-lost recovery.

## 4. Known gaps on this branch

| Item | State |
|---|---|
| `cargo xtask test-ui` | Runs the headless `ochart-render`, `ochart-ui`, `ochart-engine` and `ochart` suites (CPU rasterizer snapshots + interaction); `OCHART_GPU_TESTS=1` adds the opt-in Direct3D 11 GPU smoke test |
| Phase B app features (issue #23 part 2) | Implemented in part 2a/2b: studies UI, drawings command system, alerts UI + DPAPI `SecretStore` + signed webhook delivery worker + notifications, replay UI/controller, live wave-1 venue feeds, imported datasets, PNG/CSV/workspace exports + import, Windows UIA app wiring, local crash-log writer. Still open: keyboard chart crosshair navigation, in-app shortcuts screen, per-drawing style editor, arbitrary saved layouts — see [docs/user-guide.md](user-guide.md) section 18 |
| App-side DPAPI-backed `SecretStore`, crash-log writer and app-level redaction | Implemented (#23 part 2b): `DpapiSecretStore` (`secrets/<id>.bin`), `alert-state.json` sidecar, webhook log redaction, local crash log; manual crash-log inspection before the release remains in section 3 |
| Live venue real-endpoint soak (1 hour per venue) | Manual release check (outside the gate); automated tests use local mock HTTP/WebSocket servers only |
| README screenshots | Deferred until Phase B completes the app surface (tracked with #23) |
| Live venue smoke tests | Opt-in environment-gated manual runs, outside the gate |
| Installer icons/Start Menu/upgrade/uninstall on clean machines | Verified manually before the beta release |
| Golden visual regression in CI | Goldens are CPU renders compared in `cargo test -p ochart --test goldens` (WIC PNG decode); they run in CI via `cargo xtask check`; the GPU `--smoke` run is local (`cargo xtask package`) |
