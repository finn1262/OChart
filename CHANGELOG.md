# Changelog

All notable changes to OChart are documented in this file. The format follows Keep a Changelog and the project uses semantic versioning once releases begin.

## [Unreleased]

### Added

- M0 workspace scaffold: Cargo workspace with all planned `crates/ochart-*`, `apps/ochart` and `xtask`, pinned Rust 1.100.1 toolchain, formatting and lint configuration.
- `cargo xtask` automation: `check` (rustfmt, clippy `-D warnings`, locked tests, `cargo metadata` + source-scan crate boundary check, `cargo deny`, gitleaks), `build`, `test-ui` placeholder, `bench`, `package` placeholder and `verify`.
- Placeholder information fetcher: `ochart-core` time/timeframe/bar/series types and validation, `ochart-sdk` `DataAdapter` contract (with rustdoc example), `ochart-data` deterministic normalization, `ochart-adapters` deterministic synthetic `PlaceholderAdapter` capped at 100,000 bars, and the `ochart fetch` command that emits chart-ready CSV.
- License files and decision records: ADR 0001 (architecture and crate boundaries) and ADR 0003 (AGPL-3.0-only application, Apache-2.0 reusable crates, DCO).
- GitHub workflow files: CI running `cargo xtask check` and `cargo xtask build` on Windows, issue templates, pull request template and CODEOWNERS.
- Public project documentation: README, CONTRIBUTING, SECURITY and CHANGELOG.
- Keyless-first public data source policy: ADR 0004 and `docs/data-sources.md` catalogue (snapshot 2026-12-25); M4 wave-1 keyless crypto adapters are tracked in issue #9 with fast-follows in #10-#12. Docs/comments only; no runtime change. `fixtures/README.md` now records the synthetic-fixture rule.
- M0 spike A Direct3D 11 renderer (issue #3): `ochart spike-a` opens a native Win32 window with a Direct3D 11 flip-model swap chain and our own HLSL pipeline drawing 100,000 instanced candlesticks, grid and DirectWrite axis labels, with mouse-wheel zoom anchored at the cursor, drag pan, resize and Esc/close exit. Adds `ochart-platform-windows` window/input wrapper, `ochart-text-directwrite` label rasterizer and `ochart-gfx-d3d11` renderer (runtime HLSL compile via `d3dcompiler_47.dll`, device-lost rebuild). Adds `--benchmark` timings, `--simulate-device-loss-at`, ADR 0002 and 13 tests (54 total: 53 unit + 1 doctest). Uses `windows` 0.101.0 with `std` only to stay inside the D8 license allowlist.

### Changed

- Crate boundary source scan now matches platform API tokens at identifier boundaries, so the approved internal `ochart_platform_windows::` path is not flagged as raw `windows::` use.

- Public README and `.gitignore` updated for the approved native Windows/Rust plan (v2.0).
