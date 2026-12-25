# example-adapter - external `DataAdapter` example (SDK beta)

A minimal, dependency-free OChart SDK example (Apache-2.0) that implements `ochart_sdk::DataAdapter` over an embedded synthetic CSV fixture. No network, OS calls, async runtime or external crates beyond `ochart-core` and `ochart-sdk`.

- `src/lib.rs` - `CsvAdapter`: strict CSV parsing into `ClosedBar`, complete-bucket UTC aggregation for higher timeframes, deterministic closed-bar emission through `BarSink` (no look-ahead, no forming bars).
- `fixtures/sample_ohlcv.csv` - 120 synthetic 1-minute bars for `CSV:DEMOUSD` starting 2026-01-01T00:00:00Z (generated deterministically; not market data).
- `src/main.rs` - small runnable demo.

```powershell
cargo test -p example-adapter
cargo run -p example-adapter
cargo run -p example-adapter -- 5m 4
```

See [docs/sdk/README.md](../../docs/sdk/README.md) for the contract, compatibility policy and how to start your own adapter.
