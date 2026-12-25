# OChart SDK beta - data adapters and indicators

`ochart-sdk` (Apache-2.0) is the public extension surface of OChart. It contains **contracts and versioned metadata only**: traits, descriptors, request/output types and errors. It performs no IO and has no UI, storage or network code. Its only dependency is `ochart-core` (bar, series and timeframe types).

OChart v1 uses **compile-in extensions**: your Rust crate is compiled into the workspace and wired in the composition root. There is no runtime plugin loading, scripting, bytecode or downloaded code (AGENTS.md section 6). The SDK is in **beta** (`0.1.0-beta.1`): the contracts work and both worked examples build and pass tests, while the 0.x compatibility policy below still applies.

## Contract versions

| Contract | Trait | Version constant | Current |
|---|---|---|---|
| Data adapter | `ochart_sdk::DataAdapter` | `DATA_ADAPTER_CONTRACT_VERSION` | 1 |
| Indicator | `ochart_sdk::IndicatorDefinition` | `INDICATOR_CONTRACT_VERSION` | 1 |

Every descriptor carries the contract version it was built against (`AdapterDescriptor::contract_version()`, `IndicatorDescriptor::contract_version()`). Additive changes with defaulted methods are non-breaking. Removing or changing an existing method, type or semantic increments the constant and requires a compatibility note and an ADR.

### Compatibility policy (0.x)

- The workspace version is `0.x` during the beta. A **minor** release may contain breaking changes to Rust APIs, but any break to an SDK contract increments the contract version constant and is listed in [CHANGELOG.md](../../CHANGELOG.md) and the PR/ADR that made it.
- Patch releases and the `-beta.N` suffix on the same `0.x.y` do not break SDK contracts.
- Recompile extensions against the matching OChart version: v1 extensions are compiled in, so there is no binary ABI to preserve.
- After `1.0.0`, normal semantic versioning applies to the Apache-2.0 crates.

## Data adapter contract (`DataAdapter`)

```rust
pub trait DataAdapter {
    fn descriptor(&self) -> &AdapterDescriptor;
    fn fetch(&self, request: &FetchRequest, sink: &mut dyn BarSink) -> Result<(), AdapterError>;
}
```

| Type | Purpose |
|---|---|
| `AdapterDescriptor` | Validated static identity: id (lowercase ASCII letters, digits, `-`), display name, contract version and capabilities. |
| `AdapterCapabilities` | `supports_history()` and `supports_forming_updates()`. Declare only what the adapter really emits. |
| `FetchRequest` | One series (`SeriesKey` = venue, symbol, timeframe), `limit()` closed bars and optional `end_time()` cutoff in UTC epoch milliseconds. |
| `BarSink` | Receives `ochart_core::BarUpdate::Closed` / `BarUpdate::Forming` updates. |
| `AdapterError` | Human-readable error with `Display`/`Error`; no panics on bad input. |

**Semantics your adapter must honour**

1. Emit updates in chronological order, closed bars before any forming update.
2. Emit closed bars only for bars fully completed at or before `end_time` (when set); when unset, document your default cutoff. Closed bars must have strictly ascending, unique times and finite OHLCV values (`ochart_core::ClosedBar::new` enforces finite values, high/low ranges and non-negative volume).
3. A forming bar is provisional: it belongs to the bucket containing the cutoff, is never mixed into closed history and never triggers bar-close logic.
4. `limit == 0` emits nothing. Never emit a bar whose timestamp is outside the requested series/timeframe.
5. Errors leave the caller free to discard partial output. Validate external payloads (CSV, JSON, network frames) defensively; never panic.
6. Adapters are **synchronous and callback-driven**. Threading, queues, retries and cancellation are owned by the composition root. Do not read clocks, environment or global mutable state inside `fetch`; inject what you need through your struct so tests stay deterministic.

### Worked example: `examples/example-adapter`

`CsvAdapter` implements the contract over an embedded synthetic CSV fixture (120 one-minute bars for `CSV:DEMOUSD`, [fixtures/sample_ohlcv.csv](../../examples/example-adapter/fixtures/sample_ohlcv.csv); deterministic synthetic data, not market data). It parses the CSV strictly with line-numbered errors, emits closed bars only, and aggregates complete UTC buckets when the request asks for a higher timeframe.

```powershell
cargo test -p example-adapter
cargo run -p example-adapter              # latest 8 one-minute bars
cargo run -p example-adapter -- 5m 4      # latest 4 aggregated five-minute bars
```

## Indicator contract (`IndicatorDefinition`)

```rust
pub trait IndicatorDefinition: Send + Sync {
    fn descriptor(&self) -> &IndicatorDescriptor;
    fn compute(&self, bars: &[ClosedBar], settings: &StudySettings)
        -> Result<IndicatorOutput, IndicatorError>;
}
```

| Type | Purpose |
|---|---|
| `IndicatorDescriptor` | Validated identity (`id`, `name`, `description`), `inputs()`, `plots()` and `contract_version()`. At least one plot is required; ids are unique. |
| `InputSpec` | Typed input schema: `InputSpec::float`, `integer`, `boolean`, `choice` with optional bounds/step/choices; the default value fixes the accepted kind. |
| `PlotSpec` / `PlotPlacement` / `PlotKind` | Plot id, label, placement (`Overlay` on the price pane or `OwnPane`) and kind (`Line`, `Histogram`, `Area`, `Dots`) plus default RGBA color. |
| `StudySettings` | Values keyed by input id: `from_defaults(&descriptor)`, `with_value`, typed getters `get_f64`, `get_int`, `get_bool`, `get_choice`, and `validate(&descriptor)`. |
| `IndicatorOutput` / `PlotSeries` | One series per descriptor plot, in descriptor order, with exactly one value per input bar. |
| `IndicatorError` | Human-readable error; implementations return `Err`, never panic. |

**Rules your indicator must honour**

1. Call `settings.validate(&self.descriptor)?` first and return an error for missing, mistyped or out-of-range settings.
2. `compute` is pure and deterministic: no IO, clocks, threads, randomness or global mutable state.
3. **No look-ahead:** output value at index `t` may depend only on `bars[0..=t]`. Never index beyond the bar being computed.
4. Warmup positions are `NaN`, and `NaN` may appear only as a leading prefix. Infinite values are invalid. Call `IndicatorOutput::validate(&descriptor, bars.len())` before returning so contract violations surface as errors.
5. Handle degenerate cases explicitly and deterministically (empty input, flat window, zero base values, insufficient bars). For example `example-indicator` reports a zero base close as `0.0` in percent mode (an interior `NaN` is not allowed) and returns the absolute point change in absolute mode (`percent = false`), so a move from `0.0` to `5.0` gives `5.0`.
6. The SDK contract is **batch** `compute`. The incremental runtime (`ochart-indicators`) is an internal crate feature for built-in studies; third-party studies are evaluated through `compute` for each closed-bar revision and through the same pure path for forming previews.

### Worked example: `examples/example-indicator`

`ExampleRoc` (id `example-roc`) is a Rate of Change study with a bounded integer `period` input (1..=500, default 14), a `percent` toggle and one line plot in its own pane. Its unit tests cover hand-computed values, both modes, warmup, empty input, the zero-base case in both percent and absolute modes, invalid settings and prefix stability (no future bars read).

```powershell
cargo test -p example-indicator
cargo run -p example-indicator
```

## Adding your own extension

1. Copy the closest example under `examples/` (or add a crate outside the workspace that depends on `ochart-core` and `ochart-sdk` by path; the crates are not published to crates.io during the beta) and rename the package.
2. Keep the needed workspace dependencies minimal: `ochart-core` and `ochart-sdk` are enough for most indicators and offline adapters. Runtime dependencies must stay inside the approved D8 foundation allowlist (`serde`/`serde_json`, `windows` for backends, `ochart-net` for approved network access); add a `CRATE_RULES` entry in `xtask/src/boundary.rs` if you contribute the crate in-tree.
3. Give every public item rustdoc; crates in the workspace deny `unsafe` (`#![forbid(unsafe_code)]`) and treat `missing_docs` as an error under `clippy -D warnings`.
4. Add deterministic tests using synthetic data only. Never commit real venue market data (ADR 0004).
5. Wire the extension in the composition root. In v1 the application registers adapters and indicators at compile time. The app ships the nine built-in studies in the Indicator menu, Studies panel and command palette with settings, background compute and diagnostics ([docs/user-guide.md](../user-guide.md) section 7). There is **no runtime loader and no generic third-party extension UI** yet: a custom study compiled into the tree uses the same `IndicatorDefinition` contract, but exposing it in the app's study catalog needs a composition-root change, and custom adapters are wired the same way as the wave-1 venue registry.

## Status and known gaps

- `ochart-sdk` contract version 1 and the two examples above with their tests are included on the merged tree (PR #43) and gated by `cargo xtask check`. The app ships the nine built-in studies and the seven wave-1 keyless venue adapters; no external crate is linked dynamically.
- Warmup lengths are implicit (the `NaN` prefix), not a descriptor field; adding optional metadata is an additive change.
- There is no serialized incremental-state format and no SDK-level incremental-study trait (`ochart_indicators::IncrementalStudy` is a public trait of the `ochart-indicators` crate for built-in studies, outside `ochart-sdk`); both are documented follow-ups in [docs/studies.md](../studies.md).
- The example adapter reads an embedded CSV rather than HTTP; live venue adapters in `ochart-adapters` show the `ochart-net`-backed pattern and are covered by [docs/adapters.md](../adapters.md).
- The app-side extension registry/UI for third-party extensions is not in the executable yet: the Indicator menu, Studies panel and palette expose the nine built-in studies, the Venue picker exposes `DEMO` plus the seven wave-1 venue adapters, and `extensions` are wired by editing the composition root (`apps/ochart`). The SDK contracts are stable enough for the beta; the extension-discovery/UI surface is a follow-up.
