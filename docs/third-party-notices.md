# Third-party notices

OChart is built from scratch: the chart engine, renderer, UI toolkit, text layout, data layer, venue adapters, storage format, indicators, alerts, replay and protocol clients are our own code (AGPL-3.0-only for the application and non-reusable crates, Apache-2.0 for the reusable library crates; see [LICENSE](../LICENSE), [LICENSE-APACHE](../LICENSE-APACHE) and [ADR 0003](adr/0003-license.md)). This file lists the third-party components that are linked into or redistributed with OChart `0.1.0-beta.1`, plus the one build-time exception and the bundled timezone data.

The authoritative dependency graph is `Cargo.lock`; `cargo deny check` (run by `cargo xtask check`) enforces the license allowlist in `deny.toml` (MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, MPL-2.0).

## Runtime dependencies linked into `ochart.exe`

### `windows` 0.101.0 (and its 0.101.0 family crates)

- **Crates:** `windows`, `windows-collections`, `windows-core`, `windows-future`, `windows-link`, `windows-numerics`, `windows-reference`, `windows-result`, `windows-strings`, `windows-threading`, `windows-time` (all version 0.101.0).
- **Project:** Microsoft `windows-rs` - <https://github.com/microsoft/windows-rs>
- **License:** MIT OR Apache-2.0 (used under the permissive terms of the dual license).
- **Use:** official Win32 / COM / WinRT bindings for Direct3D 11 + DXGI, DirectWrite, windowing and input, clipboard, WIC, DPAPI, notifications, file dialogs and UI Automation. Only the approved backend crates (`ochart-gfx-d3d11`, `ochart-text-directwrite`, `ochart-platform-windows`, `ochart-net`) depend on it. Built with `default-features = false` and only the needed Win32 feature flags.

### `serde` 1.0.230, `serde_core` 1.0.230, `serde_json` 1.0.157

- **Project:** serde - <https://github.com/serde-rs/serde>, serde_json - <https://github.com/serde-rs/json>
- **License:** MIT OR Apache-2.0.
- **Use:** JSON serialization/deserialization for the workspace document/journal, alerts state and HTTP/webhook JSON payloads, and JSON import parsing. Used by `ochart-data`, `ochart-adapters`, `ochart-storage`, `ochart-alerts` and `xtask` (repo tooling, not shipped).

### `serde_json` runtime dependencies

| Crate | Version | Project | License | Use |
|---|---|---|---|---|
| `itoa` | 1.0.19 | <https://github.com/dtolnay/itoa> | MIT OR Apache-2.0 | Fast integer formatting for JSON numbers |
| `memchr` | 2.8.4 | <https://github.com/BurntSushi/memchr> | Unlicense OR MIT (used under MIT) | Byte search inside JSON parsing |
| `zmij` | 1.0.23 | <https://github.com/dtolnay/zmij> | MIT | Float formatting for JSON numbers |

## Build-time only dependencies (not linked into the product binary)

`serde`'s `derive` feature pulls the proc-macro build chain at compile time only:

| Crate | Version | Project | License |
|---|---|---|---|
| `serde_derive` | 1.0.230 | <https://github.com/serde-rs/serde> | MIT OR Apache-2.0 |
| `proc-macro2` | 1.0.107 | <https://github.com/dtolnay/proc-macro2> | MIT OR Apache-2.0 |
| `quote` | 1.0.47 | <https://github.com/dtolnay/quote> | MIT OR Apache-2.0 |
| `syn` | 3.0.10 | <https://github.com/dtolnay/syn> | MIT OR Apache-2.0 |
| `unicode-ident` | 1.0.27 | <https://github.com/dtolnay/unicode-ident> | (MIT OR Apache-2.0) AND Unicode-3.0 |

**License exception - `unicode-ident`.** `unicode-ident` is a transitive build-time dependency of `serde_derive` (via `proc-macro2`) and is licensed `(MIT OR Apache-2.0) AND Unicode-3.0`. Unicode-3.0 is an OSI-approved permissive license but is not in the general D8 allowlist, so `deny.toml` carries one narrow per-crate exception: `{ crate = "unicode-ident", allow = ["Unicode-3.0"] }`. The crate is compiled for the host during the build only and is not linked into `ochart.exe`. This exception was accepted during M4 storage work (#21) and recorded in ADR 0001 and the decision log; see [docs/storage.md](storage.md).

Dev-only crates allowed by D8 (`proptest`, `criterion`, `tempfile`) are not used by the current workspace.

## Bundled timezone data

### IANA Time Zone Database (tzdata 2026f)

- **Source:** IANA Time Zone Database (tzdb) release **tzdata 2026f** / **tzdb 2026f** (2026-10-28), <https://www.iana.org/time-zones>.
- **License:** public domain (the tz database is explicitly placed in the public domain by its authors; see the `LICENSE` file in the upstream tzdata distribution).
- **What is bundled:** ten compiled TZif files generated with upstream `zic` from the unmodified `tzdata2026f` sources, embedded in `ochart-core` for display timezones:
  `UTC`, `America/Chicago`, `America/Los_Angeles`, `America/New_York`, `Asia/Kolkata`, `Asia/Shanghai`, `Asia/Tokyo`, `Australia/Sydney`, `Europe/Berlin`, `Europe/London`.
- **Provenance:** archives, SHA-256 checksums and the compile recipe are recorded in `crates/ochart-core/tzdata/README.md`. Display timezones are view-only; stored timestamps are always UTC epoch milliseconds.

## Fonts, icons, assets and data

- **Fonts:** OChart bundles no fonts. The UI uses system fonts already present on Windows (Segoe UI Variable / Segoe UI; Cascadia Mono / Consolas for diagnostics).
- **Icons:** the application icon (`packaging/ochart.ico`, own design) and UI icons are original OChart assets. The M0 design draft lists the application-menu glyph as `(O)`; it is a text glyph, not a third-party logo.
- **Market data:** no market data is bundled or redistributed. The demo series and all test fixtures are deterministic synthetic data generated by our own code (`ochart-data` demo generator, `ochart-adapters` synthetic provider-shaped fixtures, `fixtures/` benchmark fixtures, `examples/example-adapter/fixtures/sample_ohlcv.csv`). Keyless public venue feeds are fetched directly by the user's local instance; see [docs/data-sources.md](data-sources.md) and [ADR 0004](adr/0004-keyless-data-sources.md).
- **Not affiliated with TradingView:** OChart contains no TradingView code, assets, branding or Pine Script implementation.

## Build and packaging tools (not redistributed)

The release build and installer use the Rust toolchain (rustc/cargo, MIT OR Apache-2.0), GNU binutils `windres`/GCC runtime from the MinGW-w64 toolchain (GPL-3.0-or-later with GCC Runtime Library Exception / permissive runtime), and **Inno Setup 6** (installer compiler `ISCC.exe`, modified BSD license) to produce `ochart-<version>-windows-x64-setup.exe`. Inno Setup's own license text is available from the Inno Setup installation; Inno Setup is a build tool and is not part of the OChart source tree.

## Full license texts

- MIT: <https://opensource.org/license/mit>
- Apache-2.0: `LICENSE-APACHE` in this repository.
- Unicode-3.0: <https://www.unicode.org/license.txt>
- Unlicense: <https://unlicense.org/>
