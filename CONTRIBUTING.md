# Contributing to OChart

OChart is an early-stage open-source project (currently M0 - foundations). Contributions are welcome once the relevant issue exists; please follow the workflow below so every change is traceable and reviewed.

## Required GitHub and Git workflow

Every work item - feature, bug, refactor, docs, test, CI or chore - follows this flow:

1. **Issue first.** Search existing GitHub Issues. If none matches, open one (use the issue templates) with problem/scope, acceptance criteria, affected area, milestone and verification plan. Add type (`bug`, `enhancement`, `docs`, `test`, `refactor`, `chore`), priority (`P0`-`P3`) and milestone labels. Ideas outside v1 stay un-milestoned with `post-1.0`.
2. **Branch from fresh `main`** using `type/<issue-number>-<short-slug>` (for example `fix/42-gap-dedupe`). Work in a separate `git worktree` when tasks run in parallel.
3. **Commit** in `type(scope): summary` form (`feat`, `fix`, `docs`, `test`, `refactor`, `perf`, `build`, `ci`, `chore`), signed off with the Developer Certificate of Origin:

   ```powershell
   git commit -s -m "feat(adapters): add placeholder bar fetcher"
   ```

   Never commit generated build output (`target/`), shaders, installers, PDBs, `.env*` files or secrets. The git root is this repository; only files inside it are tracked. Never commit machine-specific paths.
4. **Push the topic branch** and open a Pull Request that links the issue (`Closes #N`), explains what/why and user impact, lists the exact gate commands and their real results, names docs/ADRs updated and states risks/rollback. Use the PR template.
5. **Independent review.** The author never approves their own PR. A reviewer with fresh context checks the frozen diff for scope, invariants, crate boundaries, style, tests, security, license, docs and registry accuracy. Resolve every thread; new commits after review need re-review.
6. **Green required checks** before merge: CI (`cargo xtask check` on Windows) and local gate evidence. Never merge with failing, skipped or bypassed checks.
7. **Squash merge** into protected, append-only `main`. Never commit directly to `main`, force-push it or rewrite its history. After merge, delete the branch and worktree.

Tags and GitHub releases are owner-gated and are not part of routine PRs.

## Local setup

- Install Rust 1.100.1 for the `x86_64-pc-windows-gnu` host with rustup. `rust-toolchain.toml` pins that exact toolchain and requests `rustfmt` and `clippy`. A GNU linker (`gcc`/`ld`, for example from MSYS2 MinGW-w64 or winlibs) must be on `PATH`.
- Keep Cargo caches and build output off small system drives: set `CARGO_HOME` to a roomy drive before running gates. Release builds live under `target/` (gitignored).
- `cargo deny` and `gitleaks` must be on `PATH` for `cargo xtask check` (CI installs pinned versions).

```powershell
cargo xtask check      # fmt, clippy -D warnings, tests, cargo metadata + source boundary check, cargo deny, gitleaks
cargo xtask build      # release build of the workspace
cargo xtask test-ui    # headless UI/engine/app snapshot + interaction tests on the CPU rasterizer
cargo xtask bench      # build and run the release benchmark harness (bench/out/report.md, .json)
cargo xtask package    # release exe, portable zip, Inno Setup installer, SHA-256 sums, packaged smoke test
cargo xtask verify     # check + build + test-ui + package
```

## Code style

- Rust 2024 edition, idiomatic Rust OOP: domain objects own private state and expose intent-revealing methods; traits are interfaces; prefer composition; constructors validate and return `Result`.
- Keep it simple. No speculative abstractions, no hidden global state, no async runtime, no third-party charting/UI/windowing crates.
- Errors are explicit; no panics on external input (network frames, files, user input). Validate boundaries and keep floating-point values finite.
- Every behaviour has tests; bug fixes start with a failing regression test. Public items carry rustdoc. Comments explain why, not what.
- `unsafe` is forbidden outside the approved backend crates (`ochart-gfx-d3d11`, `ochart-text-directwrite`, `ochart-platform-windows`, and only if unavoidable `ochart-net` for FFI) and needs a `// SAFETY:` comment. Every other crate root must carry `#![forbid(unsafe_code)]`.
- Dependency direction and the per-crate foundation allowlist are enforced by `cargo xtask check` via `cargo metadata` plus a source scan, and recorded in [docs/adr/0001-architecture.md](docs/adr/0001-architecture.md). Adding a runtime crate outside the approved foundation allowlist needs owner approval and an ADR.

## License and sign-off

By contributing you agree your contribution is licensed under the license of the crate you modify (see [docs/adr/0003-license.md](docs/adr/0003-license.md)). Sign every commit with `git commit -s` (DCO). No CLA is required.

## Reporting security issues

Do not open public issues for vulnerabilities; follow [SECURITY.md](SECURITY.md).
