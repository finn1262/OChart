# Testing and release verification

> **Status (2026-12-26, `0.1.0-beta.1` development branch):** `cargo xtask check`, `cargo xtask build` and `cargo xtask package --skip-smoke` work on this branch, and the merged UI toolkit `ochart-ui` (#42) runs its headless interaction/overlay/golden tests inside `cargo test --workspace`. The packaged-executable smoke run (`--smoke --frames 20`) and the xtask `test-ui` target depend on the native app shell (issue #23), which is being integrated in a separate PR: on this branch `cargo xtask test-ui` still prints the placeholder and the current `ochart.exe` rejects `--smoke`. The default `cargo xtask package` (and therefore `cargo xtask verify`) will pass its smoke step once the app PR merges and implements `--smoke`. This page is updated with the final gate evidence before the beta release.

All commands run from the repository root in PowerShell with the pinned toolchain (Rust 1.100.1, host `x86_64-pc-windows-gnu`) and a GNU linker (`gcc`/`ld`, `windres`) on `PATH`. `cargo xtask` is a cargo alias for `cargo run --package xtask --`.

```powershell
$env:CARGO_HOME = "E:\cargo-home"   # keep caches/build output off small system drives
cargo xtask check                   # fmt, clippy -D warnings, tests, crate boundary, cargo deny, gitleaks
cargo xtask build                   # release build of the workspace (LTO, strip, embedded Windows resources)
cargo xtask test-ui                 # headless UI/engine snapshot tests (placeholder on this branch until the app merges)
cargo xtask package --skip-smoke    # portable zip, Inno Setup installer, SHA-256 sums (no smoke run)
cargo xtask package                 # the same, plus the packaged-executable smoke run (needs the app --smoke mode)
cargo xtask verify                  # check + build + test-ui + package
```

## 1. What each gate covers

| Gate | Contents |
|---|---|
| `cargo xtask check` | `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings` (with `missing_docs`, so every public item needs rustdoc); `cargo test --workspace --locked`; `xtask::boundary` (`cargo metadata` dependency rules + source scan for `unsafe` and platform tokens); `cargo deny check` (licenses, advisories, yanked, bans, sources); `gitleaks detect` over the worktree |
| `cargo xtask build` | `cargo build --workspace --release --locked` (LTO thin, `codegen-units = 1`, symbols stripped, `panic = "abort"`). `apps/ochart/build.rs` (helpers in `build_support.rs`, tested by `cargo test -p ochart --locked`) compiles `packaging/ochart.ico`, `packaging/ochart.manifest` and a `VERSIONINFO` block with `windres` and links them into `ochart.exe`; if `windres` is unavailable the plain workspace build skips the resource step with a cargo warning (and re-runs once `WINDRES`/`PATH` changes) |
| `cargo xtask fixtures` | writes or verifies (`--check`) deterministic synthetic benchmark fixtures |
| `cargo xtask bench` | release-mode benchmark harness on deterministic fixtures ([benchmarks.md](benchmarks.md)) |
| `cargo xtask package` | described in section 2 |
| CI | `.github/workflows/ci.yml` (Windows) runs `cargo xtask check` and `cargo xtask build` on pushes and pull requests |

Test suites live next to the code they cover. Highlights:

- **ochart-core / ochart-data / ochart-storage / ochart-alerts / ochart-adapters / ochart-net:** unit, golden-reference and property-style tests using synthetic data and local mock servers; storage crash-injection and corruption suites; SSRF validation, signing and redaction tests; FIPS/RFC crypto vectors. Live venue smoke tests are opt-in and ignored by default.
- **ochart-indicators:** golden vectors against the independent Python reference (`scripts/reference_indicators.py`), incremental-vs-batch parity, property tests with a deterministic PRNG and the deterministic compute swarm.
- **ochart-engine / ochart-render / ochart-replay / ochart-text / ochart-platform:** CPU-rasterizer golden snapshots, interaction state machines, layout/caret geometry, rollback and prefix-stability tests.
- **ochart-ui:** headless toolkit tests (`tests/interaction.rs`, `overlays.rs`, `text_input.rs`, `regressions.rs`) and CPU-rendered golden snapshots (`tests/goldens/*.png`: shell dark/light/high-contrast, modal, palette, menu, dropdown, tooltip, toast, tabs, virtual list); theme contrast unit tests. Run by `cargo test --workspace` / `cargo xtask check`.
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

   expecting **exit code 0** within 120 s and a line on **stdout** that contains the marker **`OCHART_SMOKE_OK`**. On failure the command prints the exit status and stdout/stderr previews and exits non-zero.

The default smoke contract is owned by the native app shell (issue #23). Branch state before that PR merges: `--smoke` is not recognised yet, so `cargo xtask package` (and `verify`) print a clear failure explanation; use `--skip-smoke` to verify the build, zip and installer. Once the app PR merges, the default smoke run must pass; `--skip-smoke` remains a development-only convenience and must not be used for release evidence.

Generated artifacts live in `dist/` (gitignored) and must never be committed. `dist/SHA256SUMS.txt` is the checksum file published with a release. Release tags, GitHub releases and publishing assets remain owner-gated.

## 3. Manual checks before the beta release

These cannot run in `cargo xtask verify` and are recorded in the release PR/issue:

- Clean Windows 10 22H2 and Windows 11 x64 machine/VM: installer reaches a working demo chart in <= 2 minutes; portable zip runs without installation; restart preserves workspaces.
- Uninstall removes program files and keeps `%LOCALAPPDATA%\OChart` unless the user opts to remove it; silent uninstall keeps data.
- `Get-FileHash` of downloaded zip/installer matches `SHA256SUMS.txt`.
- `ochart.exe` properties show FileVersion/ProductVersion `0.1.0-beta.1`, the OChart icon and the embedded manifest (per-monitor DPI v2, Windows 10/11 supportedOS).
- Keyboard-only walkthrough, UIA inspection (Accessibility Insights / Narrator), high-contrast and reduced-motion checks, grayscale audit: see [docs/accessibility.md](accessibility.md#8-verification-checklist-and-status).
- Local crash log inspection (contains no secrets, lives under `%LOCALAPPDATA%\OChart`, never uploaded): see [docs/security/threat-model.md](security/threat-model.md).
- Release benchmark re-run on the release build against every budget in the plan.

## 4. Known gaps on this branch

| Item | State |
|---|---|
| `cargo xtask test-ui` | Placeholder message; the `ochart-ui` headless/golden suites already run under `cargo test`; the xtask target is wired to the app-level headless tests when the app shell merges |
| `ochart.exe --smoke --frames 20` | Not implemented by the current `ochart` CLI (only `fetch`, `spike-a`, `--help`); added by the app PR |
| Default `cargo xtask package` / `cargo xtask verify` | Fail at the smoke step until `--smoke` exists; use `--skip-smoke` for now |
| Live venue smoke tests | Opt-in environment-gated manual runs, outside the gate |
| Installer icons/Start Menu/upgrade/uninstall | Verified manually on clean machines before the beta release |
| App-side DPAPI-backed `SecretStore`, crash-log writer and app-level redaction | Pending the native app shell (issue #23); see [docs/security/threat-model.md](security/threat-model.md) |
| README screenshots | Deferred until the app shell renders the real UI (tracked with issue #23 / M8 docs) |
