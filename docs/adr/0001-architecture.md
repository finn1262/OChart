# ADR 0001 - Architecture, crate boundaries and foundation allowlist

- **Status:** Accepted (owner-approved 2026-12-25)
- **Deciders:** OChart owner
- **Supersedes:** the superseded v1.0 web/TypeScript/Docker planning proposal

## Context

The owner directive is that OChart is a native Windows desktop application, not browser-based (no Electron, WebView2, Tauri, local web server or browser shell). It is written from scratch with our own technology in Rust (owner-approved D4; C++23 was the documented alternative). The owner approved plan v2.0 and decisions D1-D5 and D8 on 2026-12-25.

Two constraints shape every dependency decision:

1. Product layers are ours: chart engine, GPU renderer, UI toolkit, text layout, data stack, adapters, storage formats, indicators, alerts, replay and HTTP/WebSocket clients.
2. Security and portability: the core is platform-agnostic; OS calls are isolated to backend crates; runtime dependencies are limited to a small permissive-licensed foundation allowlist.

## Decision

### Crate map and dependency direction

Dependencies point inward from `apps/ochart` and internal crates toward `ochart-core`. `cargo xtask check` enforces dependency direction and the foundation allowlist from `cargo metadata --no-deps` plus a source scan (every non-backend crate root must carry `#![forbid(unsafe_code)]` and platform API tokens are restricted to crates allowed to use them). This catches sub-table, target-specific and workspace-inherited dependency forms. Platform API tokens match only at identifier boundaries, so the approved internal crate path `ochart_platform_windows::` is not mistaken for raw `windows::` API use.

| Crate | Responsibility | Allowed internal dependencies |
|---|---|---|
| `ochart-core` | Time, bar, series and timeframe types; invariants; errors | none |
| `ochart-sdk` | Public extension contracts: `DataAdapter`, versioned metadata | `ochart-core` |
| `ochart-net` | Own HTTP/1.1 + RFC 6455 WebSocket clients over TLS (SChannel via `windows`) | `ochart-core` (+ `windows`) |
| `ochart-data` | Normalization, validation, UTC aggregation, gap recovery, CSV/JSON import, `.ochb`, demo generator | `ochart-core`, `ochart-net` |
| `ochart-adapters` | Venue adapters implementing `DataAdapter`, capability descriptors, fixtures | `ochart-core`, `ochart-sdk`, `ochart-data`, `ochart-net` |
| `ochart-indicators` | Incremental/batch indicator runtime and built-in studies | `ochart-core`, `ochart-sdk` |
| `ochart-engine` | Chart model, scales, renderers, interaction math, replay view, display lists | `ochart-core`, `ochart-render` |
| `ochart-gfx` | GPU HAL contracts | none |
| `ochart-gfx-d3d11` | Direct3D 11 + DXGI backend and HLSL shaders | `ochart-gfx` (+ `windows`) |
| `ochart-text` | Text service contracts and own text layout | `ochart-core` |
| `ochart-text-directwrite` | DirectWrite shaping, fonts and glyph rasterization | `ochart-text` (+ `windows`) |
| `ochart-render` | Display-list vocabulary/interpreter, batching, atlases, CPU reference rasterizer | `ochart-core`, `ochart-gfx`, `ochart-text` |
| `ochart-platform` | OS service contracts | none |
| `ochart-platform-windows` | Win32/WinRT implementation and UIA bridge | `ochart-platform` (+ `windows`) |
| `ochart-ui` | Own UI toolkit, widgets, focus, semantics | `ochart-core`, `ochart-render`, `ochart-text`, `ochart-platform` |
| `ochart-storage` | Versioned workspace schema, journal, snapshots, recovery, migrations | `ochart-core` |
| `ochart-alerts` | Alert rules, bar-close evaluation, dedupe, webhook delivery | `ochart-core`, `ochart-net`, `ochart-storage` |
| `ochart-replay` | Replay cursor, `ReplayView`, scheduler | `ochart-core` |
| `apps/ochart` | Composition root, commands, wiring, jobs | all product crates |
| `xtask` | Repository automation and gates (not shipped) | repo code only |

Only `ochart-gfx-d3d11`, `ochart-text-directwrite`, `ochart-platform-windows` and `ochart-net` (SChannel/CNG FFI) may use `unsafe`, each confined to small modules with `// SAFETY:` comments; `ochart-net` uses it only in `src/tls.rs` and `src/random.rs` and was added to `BACKEND_CRATES` in `xtask/src/boundary.rs`. Every other crate starts with `#![forbid(unsafe_code)]`.

### Approved foundation crates (D8)

Only permissive-licensed foundation crates are allowed, and only for the primitive listed:

- `windows` - Win32/WinRT, DXGI, Direct3D 11, DirectWrite, COM, UI Automation bindings (MIT or Apache-2.0).
- TLS: `rustls` + platform certificate store, or Windows SChannel via `windows`. **Chosen path (M0 spike C, issues #5/#18): Windows SChannel via `windows` 0.101.0 in `ochart-net`; `rustls` is not added** (see ADR 0002-spike-c-net.md).
- JSON: `serde` + `serde_json`.
- SHA-256/HMAC: RustCrypto `sha2` + `hmac`, or Windows CNG.
- Dev-only: `proptest`, `criterion`, `tempfile`.

Never: charting, UI, windowing, async-runtime, webview or scripting crates. Any other runtime crate needs owner approval and is recorded in this ADR. Every addition is checked by `cargo deny` against the permissive license allowlist (MIT, Apache-2.0, BSD, ISC, MPL-2.0).

### Per-crate foundation allowlist (enforced)

- `ochart-net`: `rustls`, `windows` (SChannel path only; the implementation uses `windows` 0.101.0 with `default-features = false` and the `Win32_Foundation`, `Win32_Security_Authentication_Identity`, `Win32_Security_Credentials` and `Win32_Security_Cryptography` features for SChannel and `BCryptGenRandom`).
- `ochart-data`: `serde`, `serde_json`, `sha2`, `hmac`.
- `ochart-adapters`: `serde`, `serde_json`.
- `ochart-gfx-d3d11`, `ochart-text-directwrite`, `ochart-platform-windows`: `windows`.
- `ochart-storage`: `serde`, `serde_json`, `sha2`.
- `ochart-alerts`: `serde`, `serde_json`, `sha2`, `hmac`.
- `xtask`: `serde_json` (tooling only, parses `cargo metadata` for the boundary check).
- Every other crate: no external foundation dependency.
- Dev-dependencies in any crate: `proptest`, `criterion`, `tempfile` only.

**Current slice (2026-12-25):** `ochart-gfx-d3d11`, `ochart-text-directwrite`, `ochart-platform-windows` and `ochart-net` use `windows` 0.101.0 (MIT OR Apache-2.0) with `default-features = false` and the `std` feature only. Disabling the default `windows-core` proc-macro helpers avoids pulling `windows-implement`/`windows-interface` and their proc-macro toolchain for no API these crates use. `ochart-gfx-d3d11` (M0 spike A #3, M1 #16) consumes Direct3D 11, DXGI, Fxc, Hlsl and the Win32 windowing features used by the GPU smoke test; `ochart-text-directwrite` (M0 spike A #3, M1 #15) consumes DirectWrite and GDI; `ochart-platform-windows` (M0 spike A #3, M1 #15) consumes Win32 windowing, input, GDI, HiDpi, comdlg32, DPAPI, WIC/WinRT and shell features; `ochart-net` (M0 spike C #5/#18) consumes `Win32_Foundation`, `Win32_Security_Authentication_Identity`, `Win32_Security_Credentials` and `Win32_Security_Cryptography` for SChannel TLS and `BCryptGenRandom`.

`serde` 1.0.230 and `serde_json` 1.0.157 (D8-approved JSON foundation) are used by `ochart-data` (manual `serde` traits, no derive) and `ochart-storage` (derive); `ochart-adapters` and `ochart-alerts` are allowed the same crates when their M4/M6 slices land. `ochart-core`, `ochart-sdk`, `ochart-indicators`, `ochart-engine`, `ochart-replay`, `ochart-render`, `ochart-gfx`, `ochart-text`, `ochart-platform` and `ochart-ui` use the Rust standard library only. `xtask` uses `serde_json` for the metadata-driven boundary check and fixture/bench tooling.

### Decision log - build-time `unicode-ident` license exception (2026-12-25)

Enabling serde's standard `derive` feature (`ochart-storage`, and later crates that choose derive) pulls the build-time proc-macro chain `serde_derive -> syn -> proc-macro2 -> unicode-ident`. `unicode-ident` 1.0.27 is licensed `(MIT OR Apache-2.0) AND Unicode-3.0`; its Unicode-3.0 option (a permissive OSI-approved license) is not in the D8 list (MIT, Apache-2.0, BSD, ISC, MPL-2.0) and was rejected by `cargo deny`. Because D8 already approves `serde` + `serde_json` as the JSON foundation and derive is a standard part of using serde, the delivery lead accepted a narrowly scoped exception on 2026-12-25 under the owner's "implement the plan end to end" directive: `deny.toml` allows `Unicode-3.0` for the single crate `unicode-ident` only. `unicode-ident` is a proc-macro build dependency (not linked into the binary at runtime); MIT/Apache-2.0 remain the license of the rest of the tree. No other license or crate exception is granted; this entry is recorded for the owner's review. `ochart-data` deliberately avoids the derive feature and needs no exception.

### TLS foundation decision (M0 spike C)

On 2026-12-25 the M0 spike C / M4 `ochart-net` workstream (issues #5 and #18) proved TLS WebSocket connectivity on the pinned `1.100.1-x86_64-pc-windows-gnu` toolchain by implementing a blocking SChannel client in `ochart-net` directly over the `windows` crate (mandatory `// SAFETY:` comments, unsafe confined to `src/tls.rs` and `src/random.rs`, safe public API). Certificate chain, expiry and host name are validated by SChannel with `SCH_CRED_AUTO_CRED_VALIDATION` against the Windows trust store and the target host passed to `InitializeSecurityContextW`; a live negative smoke test with a mismatched host name is rejected with `SEC_E_WRONG_PRINCIPAL`. No `rustls` dependency or new runtime crate was added. The live smoke command, real output, protocol notes and limitations are recorded in `docs/adr/0002-spike-c-net.md`. Spike C verdict: **pass**; this resolves the TLS choice left open by D8 in favour of the SChannel path.

## Placeholder information fetcher (first M0 slice)

The placeholder adapter caps a single request at 100,000 closed bars and the CLI rejects larger `--bars` values with an explicit error, so user input cannot trigger unbounded loops or allocations.

The owner supplied keyless public source research on 2026-12-25; ADR 0004 records the keyless-first policy and `docs/data-sources.md` the catalogue. Real venue adapters arrive in M4 (wave 1: Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid and Deribit; issue #9). Until then:

- `ochart-core` owns validated domain types: UTC epoch-millisecond `Time`, `Timeframe`, `SeriesKey`, `ClosedBar`, `FormingBar` and `BarUpdate`. Construction validates finite OHLCV values, range consistency and non-negative volume; closed and forming bars are distinct types.
- `ochart-sdk` exposes the object-safe `DataAdapter` contract (`descriptor`, `fetch`) with `FetchRequest`, `BarSink` and `AdapterCapabilities`.
- `ochart-data` performs series-level normalization: sorting by bar open time and deduplicating timestamps by keeping the latest bar, with a report.
- `ochart-adapters` ships `PlaceholderAdapter`, a deterministic synthetic source (no network, no clock) that emits closed history plus one forming bar. It is clearly marked as placeholder in its descriptor.
- `apps/ochart` wires an adapter, a collecting sink and normalization into the `ochart fetch` command and renders CSV for charts and imports.

When real adapters arrive in M4, they implement `DataAdapter`; the contract, normalization and CLI wiring stay unchanged. Deterministic adapter tests use synthetic provider-shaped fixtures only - real venue market data is never committed (ADR 0004).

## Consequences

- Most product crates compile with the standard library only; the approved foundation crates in use on the merged tree are `windows` 0.101.0 (four backend crates), `serde`/`serde_json` (data and storage; adapters and alerts are allowlisted to use them when their slices land) and `serde_json` for `xtask`. The toolchain is Rust 1.100.1 for the `x86_64-pc-windows-gnu` host, edition 2024.
- `ochart-data` cannot depend on `ochart-sdk`; wiring an adapter to normalization happens in the composition root or an allowed crate. This keeps the data layer free of extension contracts.
- All three M0 spikes (A/B/C) passed on 2026-12-25 and are recorded in ADR 0002 (Spike C in detail in `docs/adr/0002-spike-c-net.md`), so the M0 decision gate is satisfied and M1+ implementation proceeds. Merged slices so far: `ochart-net` HTTP/1.1 + RFC 6455 + SChannel; `ochart-data` aggregation/series cache/.ochb/import/gaps/demo; `ochart-storage` schema v1/journal/snapshots/recovery/migrations/crypto; `ochart-indicators` 9 built-ins/runtime/compute swarm; `ochart-gfx`+`ochart-render`+`ochart-gfx-d3d11` 2D backend; `ochart-platform`+`ochart-platform-windows`; `ochart-text`+`ochart-text-directwrite`. Engine, replay, UI, adapters, alerts and the app shell follow the same workflow.
