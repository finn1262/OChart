# OChart benchmark results

Status: final M8 reference-machine record (2026-12-26, updated with the beta-hardening #52 app-level benchmark) for the merged tree at workspace version `0.1.0-beta.1` (no tag or release published). This document collects the measurements recorded for the beta: the final re-run of the deterministic fixture harness, the engine/renderer display-list timings, the indicator incremental/compute-swarm timings, and the app-level `--bench-app` and live first-batch timings added by #52. Each group uses a different harness and build path, noted below; numbers from one group are not interchangeable with another. All results are from the single reference machine and shared-desktop runs, so wall-clock variation from background load is expected.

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

# App-level benchmark (real window + Direct3D 11 + full App, release build; section 5)
cargo run --release -p ochart -- --bench-app                 # 100k bars + 3 overlay studies, 1920x1080 request
cargo run --release -p ochart -- --bench-app --panes 4       # 4 panes x 10k bars

# Live first-batch history timing (section 5.2; opt-in, contacts public venue endpoints)
$env:OCHART_LIVE_SMOKE = "1"
cargo test -p ochart --test live_feed_flows live_first_batch_real_venues_timing -- --ignored --nocapture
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

## 5. App-level benchmark and live first-batch latency (issue #52)

### 5.1 `ochart --bench-app`: frame time, working set and cold start

Source: release `ochart.exe --bench-app` (single pane: `--bench-app`, 100,000 bars + 3 overlay studies; four panes: `--bench-app --panes 4`, 4 x 10,000 bars), recorded 2026-12-26 on the reference machine. This runs the **real application composition root** on the real Win32 window and Direct3D 11 backend, not a synthetic loop: Win32 window, flip-discard swap chain, full `App` (UI toolkit layout/paint, DirectWrite text, chart display list with study legends, UI Automation projection, study worker), deterministic synthetic demo data and the study worker.

Method:

- Deterministic demo bars (`DEMO:BTCUSD` 1m, `DEMO_END_TIME_MS`) generated on the data worker. Single-pane mode attaches SMA(20), EMA(20) and Bollinger(20, 2.0) overlays through the app's `StudyManager` path and waits until the study worker reports all three Ready (plus one presented frame) before measuring. Four-pane mode switches the layout to `FourGrid` and waits until all four panes (10,000 bars each, no studies) are loaded.
- 30 warm-up frames use the same pan/zoom input as the measured run; then 240 measured frames. Each frame sends a deterministic mouse-wheel zoom at the pane centre (`delta_y` +45 for 20 frames, -45 for the next 20, repeating) and a left-button drag pan of 8 physical pixels (direction alternates every 10 frames), so the active chart pans and zooms on every frame.
- Per measured frame: `frame_app` = `App::frame`; `frame_render` = `Renderer::build_frame`; `frame_gpu_submit` = `D3d11Backend::render` + `present` call time on the CPU; `frame_total` = the sum; `frame_gap` = start-to-start interval between consecutive frames. Present is uncapped (`sync interval 0`; `--vsync` switches to 1). p50/p95/p99 use nearest rank (`ceil(p * n) - 1`).
- Cold start = process entry (first statement of `main`) to the first presented frame with demo data and all studies ready. Working set / peak working set / commit are sampled after the measured frames with `K32GetProcessMemoryInfo`. After measurement one final frame is rendered without presenting and copied back with a staging-texture readback (`read_back_buffer_rgba`), which forces completion of that frame on the GPU (sanity check: 2,025,600 non-black pixels).
- Hardware/build: AMD Ryzen 5 2600 (6C/12T), 11.9 GiB RAM, Windows 10 Pro 22H2 build 19045, Radeon RX 570 (feature level 11.1, DirectWrite text), release build of workspace `0.1.0-beta.1` + #52 (`lto = "thin"`, `codegen-units = 1`, `panic = "abort"`), rustc 1.100.1.
- **Window size caveat:** `--bench-app` requested a 1920x1080 client area, but the shared desktop is a 1920x1080 panel at **125% DPI**, so Windows clamped the created window to **1920x1055 physical pixels at DPI 1.25** (reported in every line below). The plan budget specifies 1920x1080 at 100% DPI; pixel count is within 2.3% but text/chrome are 25% larger in physical pixels, so this is not an exact 100%-DPI reproduction. Shared-desktop background load also adds run-to-run noise.

Single pane, 100,000 bars + 3 overlay studies (240 measured frames; three runs; run 3 is on the final packaged-build executable after `cargo xtask package`):

| Metric (ms unless noted) | Run 1 | Run 2 | Run 3 | Plan budget |
|---|---:|---:|---:|---|
| `frame_total` p50 / p95 / p99 / max | 5.464 / **7.254** / 8.437 / 8.570 | 5.180 / **6.528** / 7.381 / 7.734 | 6.206 / **8.030** / 8.710 / 9.894 | p95 <= 16.7; no frame > 50 |
| `frame_app` p50 / p95 | 1.716 / 2.266 | 1.749 / 2.286 | 1.937 / 2.557 | - |
| `frame_render` p50 / p95 | 0.913 / 1.664 | 0.877 / 1.469 | 1.084 / 1.890 | - |
| `frame_gpu_submit` p50 / p95 | 2.792 / 3.894 | 2.465 / 3.169 | 3.078 / 4.215 | - |
| `frame_gap` p50 / p95 / p99 / max | 5.725 / 7.614 / 8.674 / 9.160 | 5.440 / 6.930 / 7.756 / 7.999 | 6.487 / 8.432 / 8.963 / 10.104 | - |
| Cold start, process entry -> first ready frame | **329.4** | **266.7** | **321.3** | <= 1,500 (budget scenario: 20k-bar demo workspace) |
| Demo data ready (from bench start) / studies ready | 200.8 / 320.4 | 172.7 / 260.3 | 210.3 / 311.5 | - |
| Working set / peak working set (MiB) | **51.5** / 51.8 | **51.3** / 51.4 | **51.1** / 51.6 | <= 300 MB |
| Commit (MiB) | 71.3 | 71.0 | 70.7 | - |
| Final frame: readback ms, items, batches, vertices, textures | 15.5, 1110, 112, 17,949, 68 | 15.9, 1110, 112, 17,949, 68 | 22.8, 1110, 112, 17,949, 68 | - |

Four-pane grid, 4 x 10,000 bars, no studies (240 measured frames; two runs; run 2 on the final packaged-build executable):

| Metric (ms unless noted) | Run 1 | Run 2 | Plan budget |
|---|---:|---:|---|
| `frame_total` p50 / p95 / p99 / max | 15.360 / **16.084** / 17.550 / 19.041 | 15.343 / **16.096** / 20.339 / 31.463 | p95 <= 20; no frame > 50 |
| `frame_app` p50 / p95 | 1.780 / 2.398 | 2.123 / 2.809 | - |
| `frame_render` p50 / p95 | 1.063 / 1.593 | 1.406 / 2.051 | - |
| `frame_gpu_submit` p50 / p95 / p99 / max | 12.349 / 13.721 / 14.846 / 16.191 | 11.569 / 13.198 / 14.284 / 18.639 | - |
| `frame_gap` p50 / p95 / p99 / max | 15.711 / 16.677 / 17.959 / 19.467 | 15.742 / 16.606 / 20.777 / 32.099 | - |
| Cold start, process entry -> first ready frame | **249.9** | **304.7** | - |
| Demo data ready / all panes loaded | 164.7 / 211.4 | 215.8 / 253.7 | - |
| Working set / peak working set (MiB) | **34.1** / 35.2 | **34.0** / 34.3 | <= 300 MB |
| Commit (MiB) | 57.4 | 52.7 | - |
| Final frame: readback ms, items, batches, vertices, textures | 26.3, 1711, 159, 20,775, 82 | 17.4, 1711, 159, 20,775, 82 | - |

Reading the numbers:

- **Single pane 100k + 3 overlays:** total frame p95 is 6.5-7.3 ms, well inside the 16.7 ms p95 budget, with max 8.6 ms (far below the 50 ms ceiling). CPU work is dominated by `App::frame` (~1.7-2.3 ms p95) and display-list interpretation/DirectWrite glyph cache misses (~1.5-1.7 ms p95); GPU submission/Present returns in ~2.5-3.9 ms. Working set ~51 MiB is far below 300 MB. Cold start is ~0.27-0.33 s even with 100,000 bars and three studies computed on the worker, inside the 1.5 s budget (the budget's reference scenario is a 20,000-bar demo workspace).
- **Four panes x 10k:** total frame p95 is 16.1 ms in both runs, inside the 20 ms budget; max was 19.0 ms in run 1 and 31.5 ms in run 2 (one scheduling outlier, still below the 50 ms ceiling; p99 20.3 ms in run 2). Almost all of it is `frame_gpu_submit` (Present(0) returning in ~11.6-12.3 ms p50 while the DXGI/DWM path paces flips), not application or renderer CPU work (~3.5-3.9 ms p95 combined).
- **Honest limits:** `D3d11Backend` has no per-frame GPU timestamp queries or fences, so `frame_gpu_submit` measures CPU `render` + `Present` return time, not isolated GPU execution; the staging readback only proves the final frame completed (15.5-26.3 ms for the 1920x1055 copy). Full GPU-synced frame-time budget acceptance on clean 100%-DPI 1920x1080 and multi-vendor GPUs remains a manual/M9 measurement. These are single-session shared-desktop samples (three runs single-pane, two runs 4-pane; both 4-pane runs and all three single-pane runs are listed).

### 5.2 Live feed latency: first candle and live updates (issues #52 and #57)

**Issue #52 (first-batch size).** Issue #52 changed live panes from requesting the full demo history count (20,000 bars, fetched page-by-page before paint) to a single small first batch of `LIVE_INITIAL_HISTORY_BARS` closed bars; older bars page in on demand. Measured evidence (originally 500 bars):

- **Mock HTTP+WS (deterministic test `live_initial_history_is_small_and_scroll_left_pages_older_bars_until_exhausted`, debug test binary):** selecting the venue paints 500 bars in **30.4 ms** (original run) / **39.8 ms** (single-threaded re-run after adding the forming-bar + SMA-study assertions) while older-history pages are artificially delayed 700 ms; exactly one history request is issued (`limit=501` = 500 bars + one page slot, as-of-now cutoff) and nothing waits for older pages. The same test then pans to the left edge four times (500-bar pages arriving after the 700 ms delay, viewport/bar-width/right-offset preserved, no duplicates, the live forming bar kept and the attached SMA overlay recomputed to Ready over the new bar count after every prepend), and proves an exhausted probe request stops further paging.
- **Real public endpoints (opt-in ignored test `live_first_batch_real_venues_timing`, debug test binary, single reference machine/network, 2026-12-26; only counts and timings recorded, no market data):**

| Venue / series | Run | Closed bars | Forming | Contiguous | Elapsed (ms) |
|---|---:|---:|---:|---|---:|
| Binance BTCUSDT 1m | 1 (fresh client) | 500 | 1 | yes | 421.8 |
| Binance BTCUSDT 1m | 2 (same client) | 500 | 1 | yes | 81.6 |
| Coinbase BTC-USD 1m | 1 (fresh client) | 500 | 1 | yes | 1,044.0 |
| Coinbase BTC-USD 1m | 2 (same client) | 500 | 1 | yes | 470.8 |

At issue #52 both public adapters delivered the 500-bar first batch (299 bars since #57) with one forming bar well inside the 2.5 s time-to-first-candle budget, including Coinbase's multi-request pagination under its client rate limit (1.5 req/s). Caveats: debug test binary (CPU cost is negligible next to network here), one machine/network/session, not a 50 Mbps throttled or cross-venue certification, and only the REST batch is timed - window creation, adapter parsing and first paint add the tens of milliseconds seen in the mock and `--bench-app` cold-start numbers.

#### Issue #57: fast live data (cache, parallel WebSocket, low-latency updates)

**Targets:** first candle within **1 s when cached** and **2 s when not cached**; live updates on screen within **500 ms** of the source send. **Changes measured:** `LIVE_INITIAL_HISTORY_BARS` 500 -> **299** closed bars (299 closed + the forming bucket fit one OKX 300-candle page and sit inside Coinbase's 350-candle page, so every wave-1 venue's uncached first batch is a single REST request instead of Binance/Coinbase/OKX needing 2 pages at 500); one long-lived keep-alive `HttpClient` and one cached adapter instance per venue shared by the history, older-page, gap-refetch and socket workers (TLS/keep-alive pools and the venue rate-limiter bucket now survive across fetches); the WebSocket starts **in parallel** with the REST history fetch and early updates/states are buffered per pane and drained in order once history applies; reconnect REST gap healing runs on a **separate worker** so socket reads and `State::Live` are never blocked; forming updates mutate the existing chart series forming bar in place (no bars Vec clone/new SeriesData) and closed updates reuse the existing bar buffer via `clone_from`; a persistent + in-memory closed-history cache (`workspace\live-cache\live-<hash>.cache`, 24 h TTL, at most 48 entries, 2,000 bars per series, 1 MiB per file, 12 MiB total, 2 s per-series save throttle, writes on a background writer thread with temp + `sync_all` + rename, strict validation with corrupt/oversized files quarantined as `.corrupt` + load warning) paints cached bars in the selection frame with an explicit `CONNECTING` state while the network refresh runs; a failed refresh keeps the cached bars visible as `OFFLINE` with header **Retry**.

**Harness:** `apps/ochart/tests/live_latency_flows.rs` - five deterministic mock tests (local 127.0.0.1 HTTP + WebSocket servers, injected link latency, debug test binary) asserting the budgets with generous ceilings, plus the opt-in ignored `real_venues_first_paint_latency` (all seven public venues, app-level, `OCHART_LIVE_SMOKE=1`). All commands were run on the reference machine (AMD Ryzen 5 2600, 11.9 GiB RAM, Windows 10 Pro 22H2 19045, RX 570, shared desktop) on 2026-12-26; "before" numbers come from the identical harness/probe checked out at main `f52f24b` with the same mock servers and machine.

**Mock flows (debug test binary, local mock servers, injected 100/120 ms link latency; single runs, run-to-run noise of a few ms):**

| Flow (mock) | Before (`f52f24b`) | After (#57) | Budget |
|---|---:|---:|---|
| Uncached first paint, 100 ms link (Binance BTCUSDT 1m, one page) | 223.7 ms (500 bars) | 220.0 ms (299 bars) | <= 2,000 ms |
| Cached revisit in-session (memory cache) | 113.8 ms, first frame `Loading`, network fetch | **2.6-3.4 ms**, same-frame 299-bar preview in `CONNECTING` | <= 1,000 ms |
| Cached restart (new app on same root, disk cache) | 223.8 ms, network fetch | **2.9 ms** same-frame paint; refresh reaches `LIVE` 143.7 ms | <= 1,000 ms |
| Symbol switch uncached (BTCUSDT -> ETHUSDT, 120 ms link) | 117.1 ms | 139.7 ms | <= 2,000 ms |
| Symbol revisit (back to BTCUSDT) | 113.8 ms, `Loading` first frame | **2.6 ms** same-frame paint; refresh `LIVE` 136.8 ms | <= 1,000 ms |
| Timeframe switch uncached (1m -> 5m) | 116.2 ms | 141.9 ms | <= 2,000 ms |
| Timeframe revisit (5m -> 1m) | 118.4 ms, `Loading` first frame | **2.6 ms** same-frame paint; refresh `LIVE` 129.0 ms | <= 1,000 ms |
| WebSocket send -> chart forming update (uncached, 0 ms link) | 4.6 ms | 4.9 ms | <= 500 ms |
| WebSocket send -> chart closed update (uncached) | 4.1 ms | 4.4 ms | <= 500 ms |
| WebSocket send -> chart forming update (cached preview path, after refresh `LIVE`) | n/a (no cache) | **2.8 ms**; early ticks sent before the 100 ms refresh lands are buffered and drained on `LIVE` (230 -> 231, none lost) | <= 500 ms |
| TTL: revisit after 24 h + 1 min on the app clock | no cache | expired entry ignored -> `Loading` -> normal fetch (337.8 ms at 100 ms link) | - |

Mock notes: the 100/120 ms mock server is single-threaded, so the venue-selection background symbol-catalog request serializes ahead of the history request in both before and after runs; that is why the mock uncached first-paint figures are ~220 ms for a 100 ms link (two serialized 100 ms responses) and are noisy between runs. The real gains visible on the mock are the same-frame cached paints (3 ms vs 114-224 ms network fetches) and buffered early socket updates; Binance's uncached first batch was already a single page at 500 bars, so its uncached mock time is essentially unchanged, while OKX/Coinbase drop from 2 pages to 1 on real endpoints (below). Cached offline behavior: forcing HTTP 500 on the refresh keeps **299 cached bars visible** with `OFFLINE` chip, status strip `OFFLINE`, recorded feed transition and header **Retry** (never `LIVE`); after the venue recovers Retry repaints cached bars and reaches `LIVE` again. History cache files on the mock are ~11 KB for 299 bars.

**Real public endpoints (opt-in `real_venues_first_paint_latency`, debug test binary, app-level, 2026-12-26, same network session; counts/timings only, no market data):** run 1 visits each venue uncached in one app; run 2 is a fresh app on the same workspace root from the disk cache. "Live" is the time from selection until the pane reports `LIVE` (parallel WebSocket connect + first socket state after history applies).

| Venue / symbol | Before uncached first paint, 500 bars | After uncached first paint, 299 bars | After cached paint (disk cache, same frame) | Before selection -> `LIVE` | After uncached -> `LIVE` | After cached -> `LIVE` |
|---|---:|---:|---:|---:|---:|---:|
| BINANCE BTCUSDT | 523.6 ms | 501.5 ms | **5.4 ms** | 875.6 ms | 504.3 ms | 391.6 ms |
| BYBIT BTCUSDT | 350.2 ms | 273.9 ms | **3.2 ms** | 755.3 ms | 361.6 ms | 356.4 ms |
| OKX BTC-USDT | 623.2 ms | 376.0 ms | **3.2 ms** | 1,189.2 ms | 468.2 ms | 475.9 ms |
| COINBASE BTC-USD | 1,083.3 ms | 1,013.6 ms | **5.6 ms** | 2,501.7 ms | 1,374.5 ms | 1,397.5 ms |
| KRAKEN XBTUSD | 422.5 ms | 514.6 ms | **3.5 ms** | 1,452.4 ms | 944.9 ms | 922.7 ms |
| HYPERLIQUID BTC | 401.2 ms | 327.2 ms | **3.5 ms** | 646.1 ms | 369.4 ms | 300.8 ms |
| DERIBIT BTC-PERPETUAL | 655.9 ms | 559.4 ms | **3.3 ms** | 1,782.0 ms | 1,057.2 ms | 563.8 ms |

All seven venues are inside both budgets on the real endpoints: uncached first paint 0.27-1.01 s (<= 2 s; previously 0.35-1.08 s at 500 bars) and cached paint 3.2-5.6 ms in the selection frame (<= 1 s; before there was no cache and every revisit/restart re-fetched the network, taking 0.35-1.08 s and showing `Loading`). OKX improved most in the uncached flow (623 -> 376 ms) because 299 bars fit its single 300-candle page; Coinbase stayed closest to the old time (1,083 -> 1,014 ms) because its first page already carried this batch and its public API is the slowest from this network; Kraken's uncached sample was slower in this run (423 -> 515 ms) which is network variance (its 720-bar endpoint returns the whole page in one request either way). Cached revisits still perform the background refresh and reach `LIVE` in 0.30-1.40 s, so cached bars are a preview, never stale-as-live. The seven disk cache files total 115,393 bytes (~16 KB each).

**Caveats:** debug test binaries (release builds render/app frames are faster; see section 5.1); single machine/network/session with shared-desktop noise, so tens of milliseconds of run-to-run variation are expected; background symbol-catalog refreshes run concurrently on venue selection and compete for network; real venue WebSocket send timestamps are not observable from the public feeds, so source-send-to-chart latency is measured on the mock (2.8-4.9 ms) and real GUI worst case adds at most one vsync (~16.7 ms at 60 Hz) plus the release frame cost in section 5.1, leaving the 500 ms budget dominated by venue/network delivery; real 1-hour per-venue soak, keepalive/gap-heal behavior against every venue and GPU-synced live update-to-paint timing remain M9/manual checks. No new external crates were added; the cache uses plain tab-separated text with a versioned header.

### 5.3 Realtime live latency: coalescing, in-place updates, auto-reconnect (issue #71)

**Method.** The repeatable probe is `apps/ochart/tests/live_timing_probe.rs` (`#[ignore]` timing tests, no pass/fail budget assertions; run with `--ignored --nocapture --test-threads=1`). It uses local 127.0.0.1 mock HTTP + WebSocket servers with synthetic Binance-shaped data, the real `App` composition root on a headless 1440x900 viewport, and the real `Renderer::build_frame`; no real venue data is used. "Before" is unmodified main `9faa0a3`; "after" is this change. Hardware/build: AMD Ryzen 5 2600 (6C/12T), 11.9 GiB RAM, Windows 10 Pro 22H2 19045, Radeon RX 570, release test binary (workspace version `0.1.0-beta.1`, rustc 1.100.1, `lto = "thin"`). Three sequential runs per side were recorded on the shared desktop while other work ran on the same machine, so p95 and especially max carry scheduling noise (one 50-70 ms desktop preemption stall hits the tick probe in every few runs); p50 and the receipt/processing split are stable.

What each probe separates:

- **`probe_live_tick_latency`** (299 closed bars, 80 forming ticks sent 8 ms apart): the mock records the venue send instant immediately before writing each WebSocket text frame. Since #71 every `LiveMessage::Updates` carries the socket worker's frame receipt instant (captured after `read_message_timeout` returns and before adapter parsing) and the app records per-message receipt -> applied samples (`App::take_live_latency_samples`). **Network** = mock send -> socket receipt; **processing** = receipt -> pane model updated (`applied_at`); **receipt -> state frame** = receipt -> end of the `App::frame` whose display list contains the new price tag text (checked for every observed tick frame: 0 missing price tags; coalesced frames carry several ticks, so hit frames range 74-80 across runs); **receipt -> draw frame** = receipt -> after `Renderer::build_frame` (the CPU stage the windowed loop hands to Direct3D 11). The baseline had no receipt hook, so only venue send -> state / send -> draw frame are comparable there.
- **`probe_update_cost_scaling`** (299 vs 20,000 demo bars, SMA + EMA + Bollinger attached): one `apply_forming_bar` or `append_closed_bar` call (the same app-level paths used by injected live updates); the forming loop runs 10 warm-up calls then 50 measured calls, the closed-append loop runs 50 measured calls.
- **`probe_live_burst`** (299 bars + SMA, 20 closed bars and 10 forming ticks sent back-to-back while no frame is pumped, then one `App::frame`): after #71 the probe waits for `App::queued_live_updates()` to cover the whole burst before pumping, so the frame provably sees all 30 messages.
- **`probe_streaming_pan`** (12 minutes x 10 forming ticks 8 ms apart + 1 closed bar each, 3 overlay studies, repeating wheel zoom + 8 px drag pan on every frame).

The CPU reference `rasterize()` is **not** used by the windowed app (it is the headless golden/reference path); at 1440x900 it takes ~396-566 ms in release for the same frame and is reported separately so it does not pace the loop. The real windowed GPU path is `--bench-app` (section 5.1: `frame_total` p95 6.5-8.0 ms at 100k bars + 3 studies with uncapped Present(0); the GUI loop presents once per frame with vsync, adding at most one refresh interval of ~16.7 ms at 60 Hz).

**Table 1 - venue send -> on-screen split (mock loopback, 80 forming ticks, ms, 3 runs each):**

| Stage | Before `9faa0a3` | After #71 |
|---|---:|---:|
| Network: mock send -> socket receipt | not instrumented | p50 0.20-0.21, p95 2.9-4.5 |
| Processing: receipt -> pane state applied | not instrumented (part of send -> state) | p50 0.59-0.87, p95 1.6-3.6 |
| Receipt -> state visible in frame (display list price text present) | not instrumented | p50 1.54-1.79, p95 2.6-5.4 |
| Receipt -> draw frame built (`Renderer::build_frame`) | not instrumented | p50 2.08-2.36, p95 3.4-6.0 |
| Venue send -> state visible in frame | p50 2.16-3.38, p95 4.0-18.9 | p50 1.84-2.08, p95 4.6-20.3 |
| Venue send -> draw frame built | p50 2.73-4.71, p95 4.8-22.9 | p50 2.32-2.74, p95 4.9-20.8 |
| `App::frame` (pump + UI + chart display list) | p50 1.20-1.51, p95 2.1-4.2 | p50 0.78-0.90, p95 1.6-2.1 |
| `Renderer::build_frame` | p50 0.58-0.77, p95 1.1-2.4 | p50 0.38-0.45, p95 0.8-1.0 |
| CPU reference `rasterize` (headless only, 5 frames) | p50 432-566 | p50 396-446 |

Reading Table 1: on the mock, app processing p95 is **1.6-3.6 ms**, receipt -> state frame p95 is **2.6-5.4 ms**, and receipt -> draw frame p95 is **3.4-6.0 ms** - inside the 50 ms p95 goal with the remaining budget left for one vsync/present interval. The send -> state p95 range is wider (18.9 ms before vs 20.3 ms after) because the shared desktop occasionally pre-empted the test loop itself (single-run maxima 67-90 ms in both directions); the receipt split shows that the app-side part stays in single-digit milliseconds. One additional post-rebase confirmation run on the final commit (after #66 merged) measured network p50 0.16 / p95 0.83 ms, processing p50 0.99 / p95 16.2 ms, receipt -> state frame p95 17.5 ms and receipt -> draw frame p95 18.0 ms during a busy shared-desktop window (one preemption stall landed in that run; still inside the 50 ms p95 goal), with the same burst counters and flat update costs (p50 0.016-0.017 ms at 20,000 bars). Network and exchange/server delay on real venues (typically tens to hundreds of ms for internet RTT and venue emission) is outside the app and is **not** measured or claimed here; the opt-in real probes cover REST first paint only.

**Table 2 - update cost per call with 3 overlay studies (50 measured calls; forming after 10 warm-up calls; p50 / p95 ms, 3 runs):**

| Scenario | Before `9faa0a3` | After #71 |
|---|---:|---:|
| Forming update, 299 bars | 0.016-0.023 / 0.031-0.088 | 0.010-0.018 / 0.018-0.029 |
| Closed append, 299 bars | 0.025-0.028 / 0.060-0.317 | 0.010-0.019 / 0.015-0.035 |
| Forming update, 20,000 bars | 0.214-0.674 / 0.353-3.342 | 0.013-0.017 / 0.018-0.028 |
| Closed append, 20,000 bars | 0.631-2.503 / 2.534-6.244 | 0.014 / 0.023-0.160 |

Before #71 both forming and closed calls scaled with history length because the chart series and every study job cloned the full closed-bar vector (~0.96 MB at 20k bars); at 20,000 bars the closed append took up to 2.5 ms p50 / 6.2 ms p95. After #71 the same calls are flat at ~0.01-0.02 ms p50 at 299 and 20,000 bars: forming writes the provisional slot in place, closed bars append through `Chart::append_live_bars` / `SeriesData::push_closed` into the reserved history buffer, and the study worker's per-pane mirror receives only the appended bars (`StudyBarsUpdate::Append`) instead of a UI-thread snapshot clone. The 20k closed max of 0.7-5.1 ms in two runs is one scheduler-preemption outlier; p95 is 0.16 ms or lower.

**Table 3 - coalesced burst (20 closed + 10 forming in one frame, 299 bars + SMA) and streaming pan (12 closed + 121 forming updates, 3 studies, pan/zoom every frame):**

| Probe metric | Before `9faa0a3` | After #71 |
|---|---:|---:|
| Burst frame `App::frame` | 2.77-4.75 ms | 1.44-3.30 ms |
| Burst frame `Renderer::build_frame` | 1.41-2.30 ms | 1.34-2.41 ms |
| Burst batches / chart commits / forming commits | 30 separate messages applied (20 closed commits + 10 forming commits) | **1 batch, 1 chart commit, 1 forming commit** |
| Burst study jobs submitted | 20 (one per closed message) | **1** |
| Burst receipt -> applied (coalesced batch) | not instrumented | 2.0-6.0 ms |
| Streaming pan frames recorded | 770-1044 | 1394-2846 |
| Streaming pan updates / closed bars / study submits | not counted (every forming tick committed chart + scales; every closed bar submitted a job) | 133 updates, 12 closed bars, 120-123 batches + chart commits, **12 study submits** |
| Streaming pan `App::frame` p50 / p95 | 1.52-1.60 / 3.30-4.53 ms | 1.10-1.28 / 2.11-2.82 ms |
| Streaming pan `Renderer::build_frame` p50 / p95 | 0.80 / 1.83-2.24 ms | 0.57-0.66 / 1.18-1.53 ms |

The burst and streaming probes confirm the once-per-frame commit: 30 queued messages became one batch, one scale refresh, one forming commit and one study job (final bars 319 = 299 + 20, latest forming close 242.25, SMA recomputed incrementally and equal to batch). During streaming panning the 12 closed bars caused at most 12 study submissions (never one per forming tick or frame) and every pan frame stayed in the low single-digit milliseconds at p95; the 51-127 ms max in two after runs is a shared-desktop scheduling outlier, not app work (p50/p95 are lower than before).

**Limits:** mock servers run on loopback, so the "network" column measures the app's socket read/queue path, not internet or venue latency; real venue WebSocket send timestamps are not observable from public feeds, so receipt -> on-screen is the app-side claim and venue/network delay is explicitly excluded. The GUI frame path is measured as `App::frame` + `Renderer::build_frame` in the probe and as D3D11 submit/Present without vsync in `--bench-app`; a vsync-locked live-present timestamp (receipt -> first presented vsync) and a multi-hour real-endpoint live soak remain manual/M9 checks.

### 5.4 Tick timeframes (issue #72)

Tick bars (`1T`/`10T`/`100T`/`1000T` and custom `<N>T`) are a new trade-driven path, not a
replacement of the candle hot path, so no before/after app-level benchmark was recorded for
issue #72 and `cargo xtask bench` was not re-run for it. The builder (`ochart_data::TickBarBuilder`)
processes each drained frame's trades once (sort + id/fingerprint dedupe in a bounded 8,192-entry
ring + O(trades) bar aggregation), emits at most one coalesced bar batch per pane per frame
through the existing `on_live_updates`/commit path, and keeps trade-history fetches off the UI
thread. Automated tests cover correctness and exact trade counts (10-trade closes, 7-trade custom
bars, 15-trade older-page alignment), not throughput budgets; a tick-feed latency/throughput probe
against real venue trade streams remains an optional follow-up.

### 5.5 Crosshair-only display-list path (issue #124, P1-12)

`Chart::display_list_for_frame(&mut self)` caches the non-crosshair base display list behind a
two-stream FNV fingerprint of chart, view and data state; moving the crosshair appends only
`build_crosshair_overlay()` plus `build_chrome_display_list()` and never rebuilds candles,
grid or study plots. Visible-range-only culling remains in force.

Source: `cargo test -p ochart-engine --release --test perf -- --ignored --nocapture
bench_10k_bars_crosshair_movement` on the reference machine, release profile, 1920x1080,
10,000 synthetic 1m candles + 1 SMA(20) overlay, 60 frames with `pointer_move` before each
display-list build (1,436 items per frame). Nearest-rank percentiles:

| Measurement (10,000 bars) | p50 | p95 | p99 | Max | Mean |
|---|---:|---:|---:|---:|---:|
| Before: full `build_display_list()` on crosshair move | 0.287 ms | 0.503 ms | 0.572 ms | 2.121 ms | 0.331 ms |
| Before (repeat run): full `build_display_list()` | 0.340 ms | 0.484 ms | 0.523 ms | 0.532 ms | 0.342 ms |
| After: `display_list_for_frame()` (cached base) | 0.238 ms | 0.300 ms | 0.312 ms | 0.381 ms | 0.238 ms |

The cached path first used a Debug-formatting fingerprint and was then optimized to an
allocation-free numeric FNV fingerprint plus exact `PartialEq` checks on theme, drawings,
watermark, countdown, timezone and pending preview. A later shared-desktop run (CPU ~100% from
parallel worktree checks) measured full build p50=0.385 / p95=0.562 / p99=0.743 ms versus cached
p50=0.270 / p95=0.396 / p99=3.535 ms (one OS scheduling outlier; p50/p95 remain lower). The
dominant remaining cost is cloning the cached base `DisplayList` (~1,436 items); candle, grid
and study-plot computation is skipped. `p1_display_list_for_frame_reuses_base_and_matches_full_list`
verifies byte-identical output against `build_display_list()` across crosshair moves and after a
view change (cache invalidation).
## 6. Coverage, limits and what remains open

- **Covered here:** fixture generation/validation/normalization/5m rollup/lookup/CSV I/O (section 2); engine display-list emission and CPU interpreter/rasterizer cost (section 3); built-in study incremental and forming-preview cost plus deterministic swarm speedup (section 4); app-level CPU frame build + display-list + D3D11 submission/Present timings, working set, cold start and final GPU readback for 100k + 3 overlays and 4 x 10k (section 5.1); live first-batch history latency on a mock and on the Binance/Coinbase public endpoints (issue #52) plus cached/uncached first paint, symbol/timeframe switches, WebSocket send-to-chart updates, offline cached behavior and restart/TTL cache flows on mock servers and all seven public venues (issue #57, section 5.2) and coalesced newest-bar updates, the network/processing/render split, update-cost scaling at 299 vs 20,000 bars, burst coalescing and streaming-pan frame costs (issue #71, section 5.3); tick timeframes are covered by correctness tests only (section 5.4), and the 10k-bar crosshair-only display-list path is measured in section 5.5. Release budget assertions exist for incremental studies (<= 10 ms average & p95, passing) and display-list emission stays far below 16.7 ms.
- **Not measured in these harnesses:** GPU-synced per-frame execution time (no D3D11 timestamp queries; `Present(0)` return time includes DXGI/DWM pacing), 100%-DPI 1920x1080 and multi-vendor GPU/DPI runs, live bar update-to-paint p95 <= 16.7 ms, end-to-end 100k-row CSV/JSON import through the app UI (crate-level import tests exist, not this harness), clean install to first chart <= 2 minutes, 8-hour leak check, and real 1-hour per-venue live soak (including keepalive and gap-heal behavior against every real venue). These remain M9/manual release checks or are not claimed here.
- **Packaging size budget:** the portable zip 30 MiB limit is enforced by `cargo xtask package` (see [docs/testing.md](testing.md)), not by this benchmark harness.
- **Method notes:** the fixture harness measures single-process single-thread operations with small sample counts (15/10/7 measured iterations for 10k/100k/1M) and reports percentiles by R-7 interpolation; engine/indicator measurements come from release tests with their own seeds/iteration counts; app-level benchmarks are 240-frame shared-desktop runs with nearest-rank percentiles, three single-pane runs and two four-pane runs. CPU/GPU frequency, background load, DPI and OS scheduling shift timings run to run.
