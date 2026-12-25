# Fixtures

Deterministic synthetic test fixtures. Real venue responses and market data are never committed (ADR 0004): everything here is generated from fixed seeds by the generator in `generator/mod.rs`.

## Layout

| Path | Purpose |
| --- | --- |
| `generator/mod.rs` | Single std-only generator implementation, compiled into `xtask` and the bench harness through `#[path]`. No `unsafe`, no dependencies, no filesystem access (it only writes to caller-provided sinks). |
| `data/synthetic-1m-1k.csv` | Committed small fixture: 1,000 bars, seed 1,000, well under 1 MB. `cargo test -p xtask` asserts it is byte-identical to generator output. |
| `generated/` | Gitignored output of `cargo xtask fixtures`: the 10k, 100k and 1M bar sets. Never committed. |

## Built-in fixtures

| Name | Bars | Seed | Start (UTC) | Interval | Location |
| --- | ---: | ---: | --- | --- | --- |
| `synthetic-1m-1k` | 1,000 | 1,000 | 2026-01-01T00:00:00Z | 1m | `fixtures/data/` (committed) |
| `synthetic-1m-10k` | 10,000 | 10,000 | 2026-01-01T00:00:00Z | 1m | `fixtures/generated/` (ignored) |
| `synthetic-1m-100k` | 100,000 | 100,000 | 2026-01-01T00:00:00Z | 1m | `fixtures/generated/` (ignored) |
| `synthetic-1m-1m` | 1,000,000 | 1,000,000 | 2026-01-01T00:00:00Z | 1m | `fixtures/generated/` (ignored) |

The seed equals the bar count for every built-in fixture. The first bar opens at `1,767,225,600,000` ms (2026-01-01T00:00:00Z) and bar `i` opens at `start + i * 60,000` ms, so timestamps are strictly increasing and aligned to the 1m grid.

## CSV format

Header `time,open,high,low,close,volume`, LF line endings, 4 decimal places for prices and 2 for volume. Every row is a closed bar; the time is the UTC epoch-millisecond bar open time.

```text
time,open,high,low,close,volume
1767225600000,100.0000,100.1433,99.8981,100.0968,1102.20
```

Internally bars are exact fixed-point integers (prices in 1e-4 ticks, volume in 1e-2 ticks), so formatting and round-trips are byte-stable across platforms.

## Generation algorithm (generator v1)

- **PRNG:** SplitMix64 seeded with the fixture seed.
- **Price path:** mean-reverting random walk around an anchor of 100.0000. Per bar, triangular noise (sum of three uniforms, unit variance) times sigma `0.0015` plus a pull of `0.0006` toward the anchor gives the close; each bar opens at the previous close.
- **Wicks:** at least 1 tick above `max(open, close)` and at least 1 tick below `min(open, close)`, drawn uniformly up to `open * sigma` ticks.
- **Volume:** base 1,000 units times `1 + 0.35 * volume_noise + 0.25 * |noise|`, at least 0.01.
- **Arithmetic only:** addition, multiplication, division and rounding (no transcendental functions), so output is bit-identical on IEEE-754 platforms.
- **Validated invariants (`validate_bars`):** strictly increasing timestamps aligned to 1m, positive finite prices, finite non-negative volume, and `high`/`low` bracketing `open` and `close`.

The data is synthetic and fictional. Changing the algorithm requires bumping `GENERATOR_VERSION`, regenerating, reviewing the committed diff and updating the digests below.

## Commands

```powershell
cargo xtask fixtures             # write committed 1k + generated 10k/100k/1M fixtures
cargo xtask fixtures --check     # verify files on disk against generator v1 (writes nothing)
cargo xtask fixtures --only 10k  # one fixture: 1k, 10k, 100k, 1m or a synthetic-1m-* name
cargo test -p xtask              # generator invariants + committed fixture drift test
```

## Digests (FNV-1a 64)

| Fixture | Bars | Bytes | FNV-1a 64 |
| --- | ---: | ---: | --- |
| `synthetic-1m-1k` | 1,000 | 55,397 | `0x899b5929e1b849a7` |
| `synthetic-1m-10k` | 10,000 | 569,312 | `0x957a78e36659bf67` |
| `synthetic-1m-100k` | 100,000 | 5,530,218 | `0x82cd8961f5928536` |
| `synthetic-1m-1m` | 1,000,000 | 55,653,556 | `0x119ab143b4e20b93` |

The bench harness (`bench/README.md`) consumes the same generator and fixtures on every `cargo xtask bench` run.