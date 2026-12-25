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

### Changed

- Public README and `.gitignore` updated for the approved native Windows/Rust plan (v2.0).
