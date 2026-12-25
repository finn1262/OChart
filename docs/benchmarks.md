# OChart benchmark results

Status: final M8 reference-machine record (2026-12-26) for the merged tree at workspace version `0.1.0-beta.1` (no tag or release published). This document collects the measurements recorded for the beta: the final re-run of the deterministic fixture harness, the engine/renderer display-list timings, and the indicator incremental/compute-swarm timings. Each group uses a different harness and build path, noted below; numbers from one group are not interchangeable with another. All results are from the single reference machine and shared-desktop runs, so wall-clock variation from background load is expected.

## 1. Method, hardware and build

| Field | Value |
|---|---|
| Reference machine | AMD Ryzen 5 2600 Six-Core Processor (6 physical cores / 12 logical threads, 3400 MHz), 11.9 GiB RAM, Windows 10 Pro 22H2 build 19045 x64, Radeon RX 570 (GPU not used by the fixture/engine CPU-list/indicator numbers) |
| Toolchain | rustc 1.100.1 (20ddd0171 2026-11-25), `x86_64-pc-windows-gnu` host |
| Build mode | Release (`opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`, `panic = "abort"` for workspace binaries); the standalone bench harness is compiled by `cargo xtask bench` with `opt-level=3`, `codegen-units=1`, `debuginfo=0`, debug assertions off |
| Data | Deterministic synthetic fixtures only; no real venue or market data, no network access |
| Display | 1920x1080 at 100% DPI for engine measurements where relevant |

Reproduce from the repository root (PowerShell; put `CARGO_HOME` on a drive with room):

```powershell
cargo xtask bench                                                              # full fixture harness: 10k, 100k, 1M bars
cargo test -p ochart-engine --release --test perf -- --ignored --nocapture       # display-list / CPU interpreter numbers
cargo test -p ochart-indicators --release --test incremental_perf -- --nocapture # 10-study incremental step
cargo test -p ochart-indicators --release --test swarm_tests -- --nocapture      # swarm vs single-agent benchmark
```

## 2. Fixture harness final re-run (`cargo xtask bench`)

The harness (`bench/harness/`, unchanged since M0) is std-only and compiles with `rustc`; it includes the shared deterministic generator in `fixtures/generator/mod.rs`. Seeds equal bar counts, the first bar is 2026-01-01T00:00:00Z, and the harness self-checks generated bars, normalization counts, 5m bucket counts and matching FNV-1a CSV read/write digests before reporting. `aggregate_5m` is the harness's simplified core-cost rollup, not the production `ochart-data` aggregator. It covers only fixture generation, core bar operations and CSV I/O; engine, indicator and app budgets are in sections 3-4 or remain open (section 5).

Report metadata (`bench/out/report.md`, gitignored): generated **2026-12-25T23:30:57Z** (2026-12-26 07:30 local), compiler `rustc 1.100.1 (20ddd0171 2026-11-25)`, release harness build, **full** mode (10k, 100k, 1M), fixture generator v1, seed = bar count, warmup/measured iterations 2/15 (10k), 2/10 (100k) and 1/7 (1M). Hardware detected by the harness: AMD Ryzen 5 2600 Six-Core Processor (6 physical cores, 12 logical threads, 3400 MHz), 11.9 GiB RAM (12,806,840,320 bytes), Microsoft Windows 10 Pro 10.0.19045 build 19045, x86_64/windows.

Timings in milliseconds (lower is better):

| Benchmark | Fixture | Bars | Seed | Warmup | Iters | Min | p50 | p95 | p99 | Max | Mean | Unit |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| generate | synthetic-1m-10k | 10,000 | 10,000 | 2 | 15 | 1.547 | 1.640 | 1.829 | 1.933 | 1.959 | 1.661 | ms/op |
| validate | synthetic-1m-10k | 10,000 | 10,000 | 2 | 15 | 0.1048 | 0.1080 | 0.1239 | 0.1433 | 0.1481 | 0.1113 | ms/op |
| normalize | synthetic-1m-10k | 10,000 | 10,000 | 2 | 15 | 0.8872 | 1.006 | 1.173 | 1.205 | 1.213 | 1.026 | ms/op |
| aggregate_5m | synthetic-1m-10k | 10,000 | 10,000 | 2 | 15 | 0.0671 | 0.0754 | 0.0846 | 0.0848 | 0.0849 | 0.0764 | ms/op |
| lookup_100k | synthetic-1m-10k | 10,000 | 10,000 | 2 | 15 | 5.448 | 6.628 | 11.075 | 16.283 | 17.585 | 7.449 | ms/100k lookups |
| csv_write | synthetic-1m-10k | 10,000 | 10,000 | 2 | 15 | 4.241 | 4.818 | 5.356 | 5.555 | 5.605 | 4.840 | ms/file |
| csv_read_validate | synthetic-1m-10k | 10,000 | 10,000 | 2 | 15 | 4.734 | 5.156 | 5.617 | 5.795 | 5.839 | 5.149 | ms/file |
| generate | synthetic-1m-100k | 100,000 | 100,000 | 2 | 10 | 17.123 | 21.329 | 27.254 | 27.359 | 27.385 | 21.765 | ms/op |
| validate | synthetic-1m-100k | 100,000 | 100,000 | 2 | 10 | 1.447 | 1.665 | 2.409 | 2.788 | 2.883 | 1.758 | ms/op |
| normalize | synthetic-1m-100k | 100,000 | 100,000 | 2 | 10 | 27.881 | 32.023 | 37.784 | 38.474 | 38.647 | 32.620 | ms/op |
| aggregate_5m | synthetic-1m-100k | 100,000 | 100,000 | 2 | 10 | 1.166 | 1.359 | 1.537 | 1.537 | 1.537 | 1.363 | ms/op |
| lookup_100k | synthetic-1m-100k | 100,000 | 100,000 | 2 | 10 | 21.708 | 29.238 | 35.804 | 37.068 | 37.384 | 29.461 | ms/100k lookups |
| csv_write | synthetic-1m-100k | 100,000 | 100,000 | 2 | 10 | 37.443 | 39.860 | 47.622 | 48.269 | 48.430 | 41.909 | ms/file |
| csv_read_validate | synthetic-1m-100k | 100,000 | 100,000 | 2 | 10 | 58.282 | 62.401 | 75.890 | 78.364 | 78.982 | 64.255 | ms/file |
| generate | synthetic-1m-1m | 1,000,000 | 1,000,000 | 1 | 7 | 205.189 | 212.695 | 222.809 | 222.918 | 222.945 | 213.558 | ms/op |
| validate | synthetic-1m-1m | 1,000,000 | 1,000,000 | 1 | 7 | 13.800 | 15.959 | 17.587 | 17.960 | 18.053 | 15.851 | ms/op |
| normalize | synthetic-1m-1m | 1,000,000 | 1,000,000 | 1 | 7 | 445.714 | 468.608 | 485.668 | 487.981 | 488.559 | 469.495 | ms/op |
| aggregate_5m | synthetic-1m-1m | 1,000,000 | 1,000,000 | 1 | 7 | 20.480 | 21.197 | 29.244 | 30.529 | 30.850 | 23.051 | ms/op |
| lookup_100k | synthetic-1m-1m | 1,000,000 | 1,000,000 | 1 | 7 | 81.487 | 99.766 | 106.460 | 107.498 | 107.757 | 95.460 | ms/100k lookups |
| csv_write | synthetic-1m-1m | 1,000,000 | 1,000,000 | 1 | 7 | 382.630 | 390.311 | 407.681 | 409.549 | 410.015 | 394.532 | ms/file |
| csv_read_validate | synthetic-1m-1m | 1,000,000 | 1,000,000 | 1 | 7 | 590.665 | 610.182 | 626.155 | 626.514 | 626.604 | 613.098 | ms/file |

File throughput (p50):

| Benchmark | Fixture | MB/s | Bars/s | File bytes |
| --- | --- | ---: | ---: | ---: |
| csv_write | synthetic-1m-10k | 118.2 | 2,075,378 | 569,312 |
| csv_read_validate | synthetic-1m-10k | 110.4 | 1,939,300 | 569,312 |
| csv_write | synthetic-1m-100k | 138.7 | 2,508,752 | 5,530,218 |
| csv_read_validate | synthetic-1m-100k | 88.6 | 1,602,533 | 5,530,218 |
| csv_write | synthetic-1m-1m | 142.6 | 2,562,057 | 55,653,556 |
| csv_read_validate | synthetic-1m-1m | 91.2 | 1,638,856 | 55,653,556 |

Reading the re-run: on this run the harness was faster than the initial M0 skeleton baseline on most workloads (for example 100k `normalize` p50 32.0 ms vs 41.2 ms, 1M CSV read p50 610 ms vs 714 ms, CSV write 143 MB/s vs 122 MB/s at 1M); the shared desktop still shows short-sample tail noise (1M `aggregate_5m` p50 21.2 ms, p95 29.2 ms). `validate` is linear (~0.11 ms at 10k, 1.7 ms at 100k, 16 ms at 1M); `normalize` is dominated by the stable sort; `aggregate_5m` rolls 1M 1m bars into 200k complete 5m buckets plus validation in ~21 ms p50. The harness self-checks all digests and counts and aborts on mismatch; all checks passed.

## 3. Engine and renderer display list (from [docs/engine.md](engine.md))

Source: `cargo test -p ochart-engine --release --test perf -- --ignored --nocapture`, recorded 2026-12-26 on the reference machine, release profile, 1920x1080, deterministic synthetic dataset of 100,000 one-minute candles + 3 overlay line studies, 8% auto padding. Display-list emission only touches the visible index range (about 230 bars at 8 px/bar on a 1920 px canvas) plus overlays and axes.

| Workload | Items / batches | p50 | p95 | p99 | Max |
|---|---:|---:|---:|---:|---:|
| `build_display_list`, 100k bars, single pane, 3 overlays (40 runs) | 1,012 items | 0.212 ms | 0.401 ms | 0.492 ms | 0.492 ms |
| `build_display_list`, 4 panes x 10k bars, 1 overlay each (40 runs) | 2,582 items | 0.296 ms | 0.381 ms | 0.646 ms | 0.646 ms |
| `build_display_list`, 100k bars at maximum zoom-out (0.5 px bars, 20 runs) | 11,433 items | 2.008 ms | 2.972 ms | 4.507 ms | 4.507 ms |
| `Renderer::build_frame`, 1,012-item list, CPU-only, mock text rasterizer (12 runs) | 35 batches | 1.218 ms | 1.652 ms | 2.335 ms | 2.335 ms |
| CPU reference `rasterize` of that frame at 1920x1080 (8 runs) | n/a | 793.072 ms | 841.414 ms | 841.414 ms | 841.414 ms |

Notes: the recorded engine table reports p50, p95, p99 and max only (no min/mean). The CPU reference rasterizer is a correctness oracle for goldens, not a performance path; its ~0.8 s/frame is expected. Display-list build stays well inside the 16.7 ms frame budget for 100k bars; the GPU backend is separately covered by the packaged GPU smoke and headless test-ui (not a frame-time benchmark here).

## 4. Studies: incremental runtime and compute swarm (from [docs/studies.md](studies.md))

Source: tests in `crates/ochart-indicators/tests/` recorded 2026-12-26 on the reference machine, release profile unless noted, synthetic bars from the deterministic LCG. No GPU, network, storage or debug logging is involved.

### 4.1 Ten-study incremental step over 100k bars

`incremental_perf.rs`: 100,000 synthetic bars (seed `0x123456789ABCDEF0`, gaps and zero-volume bars included), studies SMA(20), EMA(20), VWAP(utc_day), Bollinger(20, 2.0), RSI(14), MACD(12, 26, 9), ATR(14), Stochastic(14, 3, 3), Volume(20) and RSI(7). Full build, then 400 appended closed bars with all 10 studies applied per new bar, then 300 forming-bar revisions.

| Measurement (release) | Full build (10 x 100k) | Incremental step per new bar (10 studies) | Forming revision step (10 studies) |
|---|---:|---:|---:|
| Total over steps | 41.88 ms | 33.726 ms over 400 bars | 12.005 ms over 300 revisions |
| Average | - | 0.08432 ms | 0.04002 ms |
| p50 | - | 0.05320 ms | 0.03340 ms |
| p95 | - | 0.06120 ms | 0.04330 ms |
| p99 | - | 0.11310 ms | 0.13250 ms |
| Max | - | 12.58360 ms (one OS scheduling outlier) | 1.22070 ms |

Two release runs gave full build 41.88/53.62 ms, incremental average 0.08432/0.08126 ms and forming average 0.04002/0.03674 ms. Budget check: the test asserts average and p95 <= 10 ms per new bar for all 10 studies over 100k bars; measured release average is 0.084 ms (p95 0.061 ms), about two orders of magnitude inside budget. The release max of 12.58 ms is a single scheduler outlier and is reported untrimmed. Debug reference from the same document: full build 478.22 ms, incremental average 0.23597 ms (p95 0.31410 ms), forming average 0.21716 ms (p95 0.32690 ms).

### 4.2 Swarm vs single-agent benchmark (10 studies x 100k bars)

`swarm_tests.rs` test `swarm_vs_single_benchmark_ten_studies_100k_bars`: 10 studies x 100,000 synthetic bars (seed `0xBEEF`), built-in executor, every result independently recomputed and reviewed. Workers: `min(available_parallelism, 6) = 6` on the reference machine; `max_retries = 1`, `reviewer_sample = 1`; both runs cost 2,000 work units (1,000 produce + 1,000 review).

| Build | Swarm elapsed | Single-agent elapsed | Speedup |
|---|---:|---:|---:|
| release (run 1) | 58.97 ms | 130.27 ms | 2.21x |
| release (run 2) | 64.21 ms | 135.18 ms | 2.11x |
| debug | 580.76 ms | 1066.42 ms | 1.84x |

The swarm overlaps producer work across up to 6 threads while the single reviewer thread verifies results as they arrive; serial reviewer verification bounds speedup below the core count. Both runs must agree within 1e-12 and produce 10 approved results with identical cost units; timing assertions cover correctness, budget and cost only.

## 5. Coverage, limits and what remains open

- **Covered here:** fixture generation/validation/normalization/5m rollup/lookup/CSV I/O (section 2); engine display-list emission and CPU interpreter/rasterizer cost (section 3); built-in study incremental and forming-preview cost plus deterministic swarm speedup (section 4). Release budget assertions exist for incremental studies (<= 10 ms average & p95, passing) and display-list emission stays far below 16.7 ms.
- **Not measured in these harnesses:** app-level GPU pan/zoom frame time p95 (including 4-pane p95 <= 20 ms and no frame > 50 ms), live bar update-to-paint p95 <= 16.7 ms, cold start to interactive <= 1.5 s, time to first candle from network <= 2.5 s, working-set memory <= 300 MB, end-to-end 100k-row CSV/JSON import through the app UI (crate-level import tests exist, not this harness), clean install to first chart <= 2 minutes, 8-hour leak check, and real 1-hour per-venue live soak. These remain M8/M9 release checks or manual measurements; they are not claimed here.
- **Packaging size budget:** the portable zip 30 MiB limit is enforced by `cargo xtask package` (see [docs/testing.md](testing.md)), not by this benchmark harness.
- **Method notes:** the fixture harness measures single-process single-thread operations with small sample counts (15/10/7 measured iterations for 10k/100k/1M) and reports percentiles by R-7 interpolation; engine/indicator measurements come from release tests with their own seeds/iteration counts and shared-desktop noise. CPU/GPU frequency, background load and OS scheduling shift timings run to run.
