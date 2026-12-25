# example-indicator - custom `IndicatorDefinition` example (SDK beta)

A minimal OChart SDK example (Apache-2.0): `ExampleRoc`, a Rate of Change study compiled against `ochart-sdk` only. No external crates beyond `ochart-core` and `ochart-sdk`, no IO, clock or global state.

- `ExampleRoc::new()` builds a validated descriptor (`example-roc`) with a bounded integer `period` input (1..=500, default 14), a `percent` boolean input and one line plot `roc` in its own pane.
- `IndicatorDefinition::compute` validates the settings, returns `NaN` for the first `period` bars (warmup), reports a zero base close as `0.0` in percent mode, returns the absolute point difference in absolute mode (`percent = false`, e.g. `0.0 -> 5.0` gives `5.0`), and validates the output against the descriptor.

```powershell
cargo test -p example-indicator
cargo run -p example-indicator
```

See [docs/sdk/README.md](../../docs/sdk/README.md) for the contract, compatibility policy and how to start your own indicator.
