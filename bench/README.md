# Benchmarks

M0 benchmark harness skeleton: deterministic measurements on synthetic fixtures. `cargo xtask bench` compiles `bench/harness/main.rs` with `rustc` in release mode, runs it on the 10k/100k/1M fixtures and writes `bench/out/report.md` plus `bench/out/report.json` (both gitignored) while printing the report to stdout.

## Commands

```powershell
cargo xtask bench                    # full run: 10k, 100k and 1M fixtures
cargo xtask bench --quick            # 10k + 100k only, fewer iterations (fast smoke run)
cargo xtask bench --iterations 3     # override measured iterations (1..=100)
cargo xtask bench --out-dir bench/out
cargo xtask bench --help
```

The harness is std-only and is not a Cargo workspace member: it adds no dependencies, no `Cargo.lock` entries and no boundary rule. It includes `fixtures/generator/mod.rs` through `#[path]`, the same generator `cargo xtask fixtures` uses, so bench inputs are byte-identical to the fixture files.

## Layout

| Path | Purpose |
| --- | --- |
| `harness/main.rs` | Entry point: argument parsing, fixture spec checks, report writing. |
| `harness/workload.rs` | Workload definitions, timing closures and deterministic self-checks. |
| `harness/stats.rs` | Warmup/measured loop, percentile summary (min, p50, p95, p99, max, mean). |
| `harness/hardware.rs` | CPU, RAM, OS and architecture detection (PowerShell CIM with environment fallback). |
| `harness/report.rs` | Markdown and JSON (`ochart-bench/1`) report renderers, UTC timestamp formatting. |
| `out/` | Gitignored: compiled `ochart-bench.exe`, scratch CSV files and `report.md`/`report.json`. |

## What is measured

| Benchmark | Unit | Operation |
| --- | --- | --- |
| `generate` | ms/op | Generate the fixture's synthetic 1m bars in memory (SplitMix64 fixed-point OHLCV). |
| `validate` | ms/op | Validate monotonic minute-aligned timestamps, finite positive prices, OHLC range and non-negative volume. |
| `normalize` | ms/op | Deterministic Fisher-Yates shuffle, stable sort by time, dedupe by time (keep first) and re-validate. |
| `aggregate_5m` | ms/op | Roll 1m bars into epoch-aligned UTC 5m buckets (open first, high max, low min, close last, volume sum) and validate. |
| `lookup_100k` | ms/100k lookups | 100,000 deterministic pseudo-random binary searches by timestamp over the fixture. |
| `csv_write` | ms/file | Serialize the fixture to CSV on disk (64 KiB chunks, 1 MiB `BufWriter`, FNV-1a digest while writing). |
| `csv_read_validate` | ms/file | Read the CSV file from disk, parse every bar and validate it. |

Scratch CSV files are written to `<out-dir>/<fixture>.csv` and reused by `csv_read_validate`.

## Report

Every report records the run environment and measurement plan before the numbers:

- timestamp (UTC), compiler version (`rustc --version`), build mode (harness flags), full vs quick mode, generator version;
- hardware: CPU model, physical cores, logical threads, max clock, total RAM, OS caption/version/build, architecture (on Windows via `Get-CimInstance` in Windows PowerShell, falling back to environment variables and `unknown`);
- results table: benchmark, fixture, bars, seed, warmup, measured iterations, min, p50, p95, p99, max, mean, unit;
- file throughput table (p50) for CSV workloads: MB/s, bars/s, file bytes;
- JSON report (`ochart-bench/1`): the same data as machine-readable fields.

Percentiles use linear interpolation between closest ranks (R-7, the NumPy default). Default iteration counts:

| Fixture | Warmup | Measured (full) | Measured (`--quick`) |
| --- | ---: | ---: | ---: |
| 10k bars | 2 | 15 | 5 |
| 100k bars | 2 | 10 | 3 |
| 1M bars | 1 | 7 | skipped |

Small sample counts make p95/p99 close to max; treat these skeleton numbers as indicative baselines, not release budgets.

## Self-checks and determinism

Inputs, seeds (seed = bar count), sizes, iteration counts and checksums are deterministic; wall-clock samples vary with machine load. Each run self-checks its results and aborts on a mismatch: generated bars must validate, `normalize` must return the input bar count, `aggregate_5m` must produce `ceil(bars / 5)` buckets, and the FNV-1a digests from `csv_write`, `csv_read_validate` and the prepared fixture file must be equal. Pure read-only workloads receive their input through `std::hint::black_box` inside the timed closure so the optimizer cannot hoist the work out of the measurement loop.

## Limits (M0 skeleton)

- Covers synthetic fixture generation, core bar operations and CSV I/O only. No engine/render/UI frame timings (M2), no `ochb` columnar I/O (M4), no indicator throughput (M5).
- `aggregate_5m` is a simplified rollup for measuring core-operation cost; it is not the production aggregator semantics (complete-bucket closure, forming bars) that arrives with `ochart-data` in M4.
- Single process, single thread; no peak-memory measurement (hardware RAM is reported instead).

Baseline measurements on the reference machine are recorded in `docs/benchmarks.md`.