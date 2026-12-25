# OChart benchmark baseline (M0 skeleton)

Status: initial M0 benchmark-harness baseline, recorded 2026-12-25 on the reference machine. `cargo xtask bench` builds `bench/harness/main.rs` with the pinned toolchain in release mode and measures deterministic synthetic fixtures through the shared generator in `fixtures/generator/mod.rs`. These numbers are an indicative baseline for the fixture generator and core bar/CSV operations only; they are not release budgets. Engine, renderer, UI, storage and indicator benchmarks arrive in later milestones and extend the same harness.

## Reproduce

```powershell
cargo xtask check        # fmt, clippy, tests, boundary, cargo-deny, gitleaks
cargo xtask fixtures     # optional: write fixtures/generated/synthetic-1m-{10k,100k,1m}.csv
cargo xtask bench        # compiles bench/harness, runs 10k/100k/1M, writes bench/out/report.{md,json}
```

The harness prints the report to stdout and writes `bench/out/report.md` and `bench/out/report.json` (both gitignored). Inputs, seeds, iteration counts and checksums are deterministic; wall-clock samples vary with machine load.

## Run environment

| Field | Value |
| --- | --- |
| Timestamp (UTC) | 2026-12-25T15:13:09Z |
| Compiler | rustc 1.100.1 (20ddd0171 2026-11-25), x86_64-pc-windows-gnu host |
| Build mode | release harness (`rustc --edition 2024 -C opt-level=3 -C codegen-units=1 -C debuginfo=0 -D warnings`; debug assertions off) |
| Mode | full: 10k, 100k and 1M bar fixtures |
| CPU | AMD Ryzen 5 2600 Six-Core Processor (6 physical cores, 12 logical threads, 3400 MHz) |
| RAM | 11.9 GiB (12,806,840,320 bytes) |
| OS | Microsoft Windows 10 Pro, version 10.0.19045, build 19045 |
| Fixture generator | v1: synthetic 1m bars, fixed seed = bar count, first bar 2026-01-01T00:00:00Z, no real market data |

Iteration plan: 10k bars = 2 warmup + 15 measured; 100k = 2 + 10; 1M = 1 + 7. Percentiles use linear interpolation between closest ranks (R-7). The machine was shared with other M0 workstreams during this run, so p95/p99/max include scheduling noise (for example `generate` on 100k varied from 17.9 ms to 27.7 ms p50 between consecutive runs).

## Results

Timings in milliseconds, lower is better. Min / p50 / p95 / p99 / max are over the measured samples.

| Benchmark | Fixture | Bars | Seed | Iters | Min | p50 | p95 | p99 | Max | Mean | Unit |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| generate | synthetic-1m-10k | 10,000 | 10,000 | 15 | 1.486 | 1.612 | 2.055 | 2.147 | 2.170 | 1.717 | ms/op |
| validate | synthetic-1m-10k | 10,000 | 10,000 | 15 | 0.1168 | 0.1230 | 0.1742 | 0.2110 | 0.2202 | 0.1360 | ms/op |
| normalize | synthetic-1m-10k | 10,000 | 10,000 | 15 | 0.8969 | 0.9673 | 1.642 | 2.529 | 2.750 | 1.108 | ms/op |
| aggregate_5m | synthetic-1m-10k | 10,000 | 10,000 | 15 | 0.1476 | 0.1577 | 0.1702 | 0.1718 | 0.1722 | 0.1584 | ms/op |
| lookup_100k | synthetic-1m-10k | 10,000 | 10,000 | 15 | 6.154 | 7.184 | 14.133 | 17.237 | 18.013 | 8.831 | ms/100k lookups |
| csv_write | synthetic-1m-10k | 10,000 | 10,000 | 15 | 4.560 | 5.312 | 10.462 | 11.206 | 11.392 | 6.345 | ms/file |
| csv_read_validate | synthetic-1m-10k | 10,000 | 10,000 | 15 | 4.797 | 5.842 | 11.861 | 12.780 | 13.010 | 7.278 | ms/file |
| generate | synthetic-1m-100k | 100,000 | 100,000 | 10 | 18.817 | 27.732 | 37.720 | 41.302 | 42.197 | 27.576 | ms/op |
| validate | synthetic-1m-100k | 100,000 | 100,000 | 10 | 1.412 | 1.570 | 2.128 | 2.165 | 2.174 | 1.670 | ms/op |
| normalize | synthetic-1m-100k | 100,000 | 100,000 | 10 | 33.738 | 41.155 | 51.968 | 54.536 | 55.177 | 42.291 | ms/op |
| aggregate_5m | synthetic-1m-100k | 100,000 | 100,000 | 10 | 1.279 | 1.628 | 2.465 | 2.520 | 2.534 | 1.777 | ms/op |
| lookup_100k | synthetic-1m-100k | 100,000 | 100,000 | 10 | 38.529 | 49.536 | 72.605 | 82.334 | 84.767 | 51.241 | ms/100k lookups |
| csv_write | synthetic-1m-100k | 100,000 | 100,000 | 10 | 42.438 | 47.766 | 63.340 | 65.509 | 66.051 | 49.807 | ms/file |
| csv_read_validate | synthetic-1m-100k | 100,000 | 100,000 | 10 | 61.671 | 66.003 | 119.590 | 140.746 | 146.035 | 75.208 | ms/file |
| generate | synthetic-1m-1m | 1,000,000 | 1,000,000 | 7 | 221.990 | 255.749 | 304.606 | 312.844 | 314.904 | 261.906 | ms/op |
| validate | synthetic-1m-1m | 1,000,000 | 1,000,000 | 7 | 16.122 | 18.980 | 26.011 | 26.098 | 26.119 | 21.252 | ms/op |
| normalize | synthetic-1m-1m | 1,000,000 | 1,000,000 | 7 | 573.233 | 585.352 | 611.449 | 611.695 | 611.756 | 592.873 | ms/op |
| aggregate_5m | synthetic-1m-1m | 1,000,000 | 1,000,000 | 7 | 21.264 | 23.087 | 26.817 | 27.867 | 28.129 | 23.522 | ms/op |
| lookup_100k | synthetic-1m-1m | 1,000,000 | 1,000,000 | 7 | 106.959 | 118.102 | 132.539 | 132.974 | 133.082 | 120.766 | ms/100k lookups |
| csv_write | synthetic-1m-1m | 1,000,000 | 1,000,000 | 7 | 425.286 | 457.287 | 508.672 | 518.295 | 520.701 | 460.834 | ms/file |
| csv_read_validate | synthetic-1m-1m | 1,000,000 | 1,000,000 | 7 | 647.995 | 713.889 | 758.576 | 759.325 | 759.512 | 718.385 | ms/file |

### File throughput (p50)

| Benchmark | Fixture | MB/s | Bars/s | File bytes | FNV-1a 64 |
| --- | --- | ---: | ---: | ---: | --- |
| csv_write | synthetic-1m-10k | 107.2 | 1,882,495 | 569,312 | `0x957a78e36659bf67` |
| csv_read_validate | synthetic-1m-10k | 97.5 | 1,711,743 | 569,312 | `0x957a78e36659bf67` |
| csv_write | synthetic-1m-100k | 115.8 | 2,093,544 | 5,530,218 | `0x82cd8961f5928536` |
| csv_read_validate | synthetic-1m-100k | 83.8 | 1,515,079 | 5,530,218 | `0x82cd8961f5928536` |
| csv_write | synthetic-1m-1m | 121.7 | 2,186,809 | 55,653,556 | `0x119ab143b4e20b93` |
| csv_read_validate | synthetic-1m-1m | 78.0 | 1,400,777 | 55,653,556 | `0x119ab143b4e20b93` |

The CSV digests equal the fixture digests in `fixtures/README.md`; the harness verifies write/read digests and aborts on a mismatch.

## Reading the baseline

- **validate** is linear: 0.12 ms for 10k, 1.6 ms for 100k and 19 ms for 1M bars (about 19 ns per 1M bar) in the shared machine's noisy conditions.
- **normalize** is dominated by the stable sort after a deterministic Fisher-Yates shuffle: 41 ms for 100k and 585 ms for 1M bars.
- **aggregate_5m** rolls 1M 1m bars into 200k complete 5m buckets plus validation in about 23 ms.
- **CSV write** streams at about 107-122 MB/s and **read + parse + validate** at about 78-98 MB/s on this machine's E: drive and CPU.
- **generate** builds the 1M-bar fixture in memory in about 0.25 s; `cargo xtask fixtures` writes it as a 55.7 MB CSV in about 3 s in the debug xtask build.
- Hardware requests and prints CPU, RAM and OS through Windows PowerShell CIM; if CIM is unavailable the report falls back to environment variables and `unknown`.

## Limits and follow-ups

- Skeleton scope: synthetic fixture generation, bar validation, sort/dedupe normalization, a simplified 5m rollup, timestamp lookup and CSV I/O. `aggregate_5m` is not the production aggregator (complete-bucket closure and forming bars land with `ochart-data` in M4).
- No engine/render/UI frame timings (M2 budgets: p95 frame time, four-pane p95), no `ochb` columnar cache benchmark (M4), no indicator throughput (M5), no peak working-set measurement yet.
- Single process, single thread. Later milestones extend `bench/harness/workload.rs` and replace this baseline with milestone-specific reports; `bench/README.md` documents the harness contract.