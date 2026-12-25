# Studies and indicator runtime (M5)

This document is the public reference for OChart's study system: the [`ochart-sdk`](../crates/ochart-sdk/src/indicator.rs)
`IndicatorDefinition` contract, the nine built-in studies in `ochart-indicators`, the incremental runtime, the
golden/property test methodology, the deterministic compute swarm, and measured performance numbers.

Indicator math and the synchronous runtime are pure computation: no UI, engine, storage, network, OS service or
clock access, no globals and no runtime dependencies outside the workspace (`ochart-core`, `ochart-sdk`, std
only). The compute swarm uses `std::thread` and `std::time::Instant` only for worker scheduling and log timing;
it performs no IO or network access and never runs inside indicator math.

## 1. SDK indicator contract (version 1)

`INDICATOR_CONTRACT_VERSION = 1` in `ochart_sdk`. Breaking changes increment the constant; until v1.0 they are
recorded in the change log and PR notes.

| Type | Purpose |
|---|---|
| `InputValue` | Typed input value: `Float(f64)`, `Int(i64)`, `Bool(bool)`, `Choice(String)`. |
| `InputSpec` | Input schema: id, label, typed default, optional inclusive `min`/`max`, optional `step`, `choices`. Constructors `InputSpec::float/integer/boolean/choice` validate ids, bounds and choices. |
| `PlotPlacement` / `PlotKind` | `Overlay` or `OwnPane`; `Line`, `Histogram`, `Area` or `Dots`. |
| `PlotSpec` | Plot schema: id, label, placement, kind, default RGBA color. |
| `IndicatorDescriptor` | Study metadata: id, name, description, inputs, plots, contract version. Ids are lowercase ASCII identifiers; input and plot ids are unique; at least one plot is required. |
| `StudySettings` | `BTreeMap<String, InputValue>` keyed by input id. `from_defaults(&descriptor)`, consuming `with_value(id, value)`, typed getters `get_f64/get_int/get_bool/get_choice`, and `validate(&descriptor)` (rejects missing keys, unknown keys, wrong kinds, out-of-bounds values and invalid choices). |
| `PlotSeries` | `plot_id` plus one `f64` per input bar; `NaN` marks warmup. |
| `IndicatorOutput` | Plot series in descriptor plot order. `validate(&descriptor, bar_count)` enforces plot ids/order, vector lengths, no infinities, and NaN only as a warmup prefix (no NaN after the first finite value). |
| `IndicatorError` | Human-readable validation/computation error. Implementations never panic on invalid settings or malformed inputs. |
| `IndicatorDefinition` | `descriptor(&self) -> &IndicatorDescriptor` and `compute(&self, bars: &[ClosedBar], settings: &StudySettings) -> Result<IndicatorOutput, IndicatorError>`. Implementations are `Send + Sync`, deterministic, pure and have no lookahead: output at index `t` depends only on bars `0..=t`. |

The trait rustdoc includes a compiling doc example (`CloseLine`) exercising the contract.

## 2. Built-in studies

All nine studies implement `IndicatorDefinition` and additionally expose an incremental state machine
(`IncrementalStudy`): `reset()`, `update(&ClosedBar)`, `write_values(&mut [f64])` (descriptor plot order) and
`snapshot() -> Box<dyn IncrementalStudy>`. Each study's batch `compute` runs its incremental state across the
input bars, so batch and incremental results are bit-identical by construction. Nothing reads bars beyond the one
passed to `update`, so forming previews built from a snapshot cannot leak into closed history.

| Id | Name | Placement | Plots (order) | Inputs (default, bounds, step) |
|---|---|---|---|---|
| `sma` | Simple Moving Average | Overlay | `sma` (Line) | `period` (20, 1..=500, 1) |
| `ema` | Exponential Moving Average | Overlay | `ema` (Line) | `period` (20, 1..=500, 1) |
| `vwap` | Volume Weighted Average Price | Overlay | `vwap` (Line) | `anchor` ("utc_day": `utc_day` / `continuous`) |
| `bollinger` | Bollinger Bands | Overlay | `middle`, `upper`, `lower` (Line) | `period` (20, 2..=500, 1), `multiplier` (2.0, 0.1..=10.0, 0.1) |
| `rsi` | Relative Strength Index | OwnPane | `rsi` (Line) | `period` (14, 1..=200, 1) |
| `macd` | MACD | OwnPane | `macd` (Line), `signal` (Line), `histogram` (Histogram) | `fast_period` (12, 1..=200, 1), `slow_period` (26, 2..=500, 1), `signal_period` (9, 1..=200, 1); requires fast < slow |
| `atr` | Average True Range | OwnPane | `atr` (Line) | `period` (14, 1..=200, 1) |
| `stochastic` | Stochastic Oscillator | OwnPane | `k` (Line), `d` (Line) | `k_period` (14, 1..=200, 1), `k_smooth` (3, 1..=50, 1), `d_period` (3, 1..=50, 1) |
| `volume` | Volume | OwnPane | `volume` (Histogram), `volume_ma` (Line) | `ma_period` (20, 1..=500, 1) |

Default plot colors are declared in each descriptor (blue/orange/purple/amber palette).

### 2.1 SMA - Simple Moving Average

- `SMA_t = (close[t - period + 1] + ... + close[t]) / period`.
- Warmup: NaN for `t < period - 1`; first finite value at index `period - 1`. `period = 1` equals the close.
- Edge behavior: flat or zero-volume windows are ordinary arithmetic means; no division by volume.

### 2.2 EMA - Exponential Moving Average

- `alpha = 2 / (period + 1)`.
- Seed: `EMA[period - 1] = mean(close[0..period])`; then `EMA_t = alpha * close_t + (1 - alpha) * EMA_{t-1}`.
- Warmup: NaN for `t < period - 1`. `period = 1` gives `alpha = 1` and tracks the close from index 0.

### 2.3 VWAP - Volume Weighted Average Price

- Typical price `tp_t = (high_t + low_t + close_t) / 3`.
- Cumulative `PV += tp_t * volume_t`, `V += volume_t`; `VWAP_t = PV / V`.
- Anchor `utc_day` (default) resets `PV` and `V` whenever the bar's UTC day index `floor(time_ms / 86_400_000)`
changes (negative epoch times use Euclidean floor division); `continuous` never resets.
- Warmup: no NaN warmup; a value exists from index 0.
- Edge behavior: volume is validated non-negative by the bar types. If cumulative volume in the current anchor is
exactly zero, VWAP falls back to the current bar's typical price (documented and matched by the reference).
Zero-volume bars later in a non-zero-volume session still contribute `0` to `PV` and `V`, leaving VWAP unchanged.

### 2.4 Bollinger Bands

- `middle_t = SMA(close, period)_t`.
- `variance_t = (1 / period) * sum((close_i - middle_t)^2)` over the window (population variance, ddof = 0);
`deviation_t = sqrt(max(variance_t, 0))`.
- `upper_t = middle_t + multiplier * deviation_t`; `lower_t = middle_t - multiplier * deviation_t`.
- Warmup: all three plots NaN for `t < period - 1`. Flat window: variance 0, bands collapse onto the middle.
Floating variance is clamped at 0 before the square root.

### 2.5 RSI - Relative Strength Index (Wilder)

- Changes `delta_t = close_t - close_{t-1}` for `t >= 1`; `gain = max(delta, 0)`, `loss = max(-delta, 0)`.
- Seed at index `period`: `avg_gain = mean(gain[1..=period])`, `avg_loss = mean(loss[1..=period])`.
- After seeding: `avg_gain = (avg_gain * (period - 1) + gain_t) / period` and likewise for `avg_loss`.
- `RS = avg_gain / avg_loss`; `RSI = 100 - 100 / (1 + RS)`.
- Warmup: NaN for indices `0..period` (first finite at index `period`); `period = 1` first finite at index 1.
- Edge behavior: both averages zero (flat prices) -> `50.0`; `avg_loss == 0` with positive gain -> `100.0`;
`avg_gain == 0` with positive loss -> `0.0`. Division by zero is never performed.

### 2.6 MACD

- Fast and slow EMAs use the EMA seed rule above (`fast_period`, `slow_period`).
- `MACD_t = EMA_fast_t - EMA_slow_t` for `t >= slow_period - 1` (NaN before).
- `signal_t = EMA(MACD, signal_period)_t` seeded with the simple mean of the first `signal_period` MACD values;
first finite at index `slow_period + signal_period - 2`.
- `histogram_t = MACD_t - signal_t` (NaN until the signal exists).
- Requires `fast_period < slow_period`; equal or reversed periods are rejected with `IndicatorError`, not clamped.

### 2.7 ATR - Average True Range (Wilder)

- First bar: `TR_0 = high_0 - low_0`. Later bars: `TR_t = max(high_t - low_t, |high_t - close_{t-1}|, |low_t - close_{t-1}|)`.
- Wilder smoothing seeds with the simple mean of the first `period` true ranges at index `period - 1`; afterwards
`ATR_t = (ATR_{t-1} * (period - 1) + TR_t) / period`.
- Warmup: NaN for `t < period - 1`. Flat bars (high = low = close = previous close) give TR = 0 and ATR = 0;
gaps widen TR through the previous-close terms.

### 2.8 Stochastic Oscillator (slow stochastic)

- Raw `%K_t = 100 * (close_t - lowest_low) / (highest_high - lowest_low)` over the last `k_period` bars
(including the current bar), defined from index `k_period - 1`.
- Smoothed `%K = SMA(raw %K, k_smooth)` (first finite at index `k_period + k_smooth - 2`).
- `%D = SMA(%K, d_period)` over defined `%K` values (first finite at index `k_period + k_smooth + d_period - 3`).
- Edge behavior: flat range (`highest_high == lowest_low`) yields raw `%K = 50.0`; no division by zero.

### 2.9 Volume

- `volume_t = bar.volume` (histogram from index 0; validated finite and non-negative by the bar types).
- `volume_ma_t = SMA(volume, ma_period)_t` (NaN for `t < ma_period - 1`).
- Edge behavior: zero-volume bars plot as 0 and enter the moving average as 0.

## 3. Independent Python reference and golden fixtures

`scripts/reference_indicators.py` is a standalone Python 3 implementation of all nine formulas (stdlib only,
its own 64-bit LCG for synthetic bars, independent of the Rust generator). Run from `app/`:

```
python scripts/reference_indicators.py
```

It writes three committed JSON fixtures under `fixtures/indicators/` (NaN warmup values serialized as `null`);
all are synthetic and total about 394 KB:

| Fixture | Contents |
|---|---|
| `small_vectors.json` | 6 cases: `small_hand_checked` (12 bars around a UTC midnight with zero-volume bars and small periods for every study), `flat_zero_volume`, `rising_zero_volume`, `ramp_defaults`, `insufficient_bars` (5 bars, warmup only), `empty_series`. |
| `synthetic_seeds.json` | 4 cases x 250/160 bars with gaps every 37/11 bars and zero-volume bars every 29/7 bars, crossing UTC midnight, default settings for all 9 studies. |
| `settings_variants.json` | 1 case x 140 bars with non-default settings for every study (including `vwap` continuous and MACD 5/13/4). |

Rust golden tests (`crates/ochart-indicators/tests/golden_fixtures.rs`) load the fixtures and require agreement
within **1e-8 relative tolerance** (scale `max(|expected|, |actual|, 1)`, NaN positions must match exactly), plus
hand-pinned expectations for the small series (for example SMA(3), EMA(4), VWAP UTC-day reset, RSI(3), ATR(3),
MACD warmup indices, Stochastic warmup indices and Volume MA). Built-in unit tests pin hand-derived values for every
study independently of Python.

## 4. Incremental runtime

`IndicatorRuntime` (in `ochart-indicators::runtime`) is a single-owner state machine for the UI/composition thread:

- **Cache key:** `(indicator_id, series, settings)`. Each entry keeps the incremental state after the last closed
bar, the full per-plot value arrays, the last closed bar, the recorded series revision, the forming-preview cache
and an LRU tick. Default `RuntimeConfig`: `cache_capacity = 64`, `queue_capacity = 32` (both must be >= 1).
- **Incremental apply:** `apply(&request, revision, &bars, forming)` returns a compact `StudySummary` (closed bar
count, last closed values, forming values, `recomputed` flag, `new_bars_applied`). Semantics:
  - same revision, same length and same last closed bar -> cache reuse (forming preview refreshed only);
  - longer history whose last previously cached bar is still unchanged and revision is either unchanged or
    increased by exactly the number of appended bars -> incremental append of the new closed bars;
  - anything else (same length with a new revision, shorter history, changed prefix anchor) -> full recompute
    from scratch. Callers that replace or refetch history should bump the revision and/or call
    `invalidate_series(&series)`; the runtime does not guess.
  - Values are read without cloning through `plot(&request, plot_id)`, `forming_values(&request)` or as a full
    clone via `output(&request)`.
- **Forming bars:** the forming bar is provisional. Its preview is computed by cloning the closed state
  (`snapshot`), applying the forming bar as one extra closed bar and discarding the clone; closed values and
  cached state are never touched. Previews are cached by forming-bar equality and cleared when closed history
  changes.
- **Cancellation and supersession:** `CancelToken` wraps a shared `AtomicBool`. `apply_with_token` checks the
  token between bars and returns `RuntimeError::Cancelled` leaving the cache unchanged (a partially applied append
  restores the state snapshot and forming preview cache and truncates value vectors). Submitting or applying a
  newer request for the same study cancels the older pending job (`JobOutcome::Cancelled`) and replaces it.
- **Bounded queue and backpressure:** `submit(request, revision, Arc<Vec<ClosedBar>>, forming)` enqueues a job
  (FIFO). When the queue is full and the request has no pending job to supersede it returns
  `RuntimeError::QueueFull { capacity }`. `run_next()` / `run_pending(max_jobs)` pop and execute jobs; work is
  checked for cancellation at bar boundaries, and cancelled jobs never update the cache. `take_outcomes()` drains
  cancellation notifications; that outcomes queue is also bounded by `queue_capacity` (oldest notification dropped
  when full, so an undrained queue cannot grow without limit). `invalidate_series` / `invalidate_all` /
  `cancel_pending` clear state.
- Errors: unknown indicator ids, invalid/missing settings, MACD fast >= slow and bar conversion failures surface
  as `RuntimeError::Indicator`, never panics.

### 4.1 Scope notes and follow-ups (plan M5 deviations)

- **Warmup metadata is implicit, not a descriptor field.** `IndicatorDescriptor` and `PlotSpec` carry no
  `warmup` value; warmup is the NaN prefix enforced by `IndicatorOutput::validate` plus the per-study warmup
  indices documented in section 2. Adding optional warmup metadata is an additive, non-breaking contract change
  for a later milestone.
- **State serialization is in-memory only.** `IncrementalStudy::snapshot` clones state for forming previews and
  cancellation rollback; there is no persisted/serialized state format yet (follow-up when saved sessions or
  checkpoints need it).
- **Runtime is single-owner and synchronous.** `IndicatorRuntime` provides the cache, bounded queue and
  cancellation but no internal compute pool or batching; threaded execution lives in the compute swarm and in
  the application's compute pool, which submits results back to the runtime on the owning thread. A dedicated
  compute-pool scheduler with coalesced batching is a follow-up.
- **Independence boundary of the reviewer.** The reviewer runs in its own thread with a fresh state through the
  SDK batch contract `compute`, so it catches handoff corruption, wrong item/settings/state and drift. For
  built-ins, batch `compute` runs the same `IncrementalStudy` implementation as producers, so algorithmic
  formula independence comes from the Python golden reference, not from a second Rust implementation.
- **Spawn-failure fallback path** (worker/reviewer thread spawn failure -> inline single-worker run) is
  implemented but not exercised by a test because forcing `thread::Builder::spawn_scoped` to fail cannot be done
  reliably without exhausting OS resources; executor failures and timeouts are covered by tests.

## 5. Deterministic compute swarm

`ochart-indicators::swarm` computes independent study jobs with a deterministic offline orchestrator (no LLM,
network or OS services; the "token budget" is an explicit deterministic work-unit budget):

- **Work units:** one unit per started `WORK_UNIT_BARS = 1000` bars of a task, minimum 1 (100k bars = 100 units).
  `SwarmConfig` defaults: `max_workers = 4`, `work_budget_units = 100_000`, `task_timeout_ms = 30_000`,
  `max_retries = 1`, `reviewer_sample = 1`. Zero workers or a zero timeout is rejected at construction.
- **Admission and budget:** items are admitted in input order when
  `cost_units * (max_retries + 2) + review_cost` (retries, first attempt, one fallback attempt, and the review when
  sampled) fits the remaining budget. Items that do not fit are not run and are reported in `skipped_items`.
  `total_cost_units` is the actual sum over all log entries and never exceeds the budget.
- **Agents and structured handoffs:** a reviewer thread (`reviewer-1`) and `max_workers` producer threads
  (`producer-1`, ...), each with a dedicated job channel; idle workers wait on their channel and exit when the run
  finishes, so a retry after a timeout always has an idle worker to run on when one is configured. Work items carry
  `StudyTask { request, revision, bars }`;
  producer outcomes carry the item index, attempt, agent id, plot series, start offset and duration. Results are
  sorted by item id, findings by item id, errors by item id; logs keep execution order.
- **Review:** the reviewer is never the producer. For every sampled item (every item when `reviewer_sample <= 1`;
  otherwise positions 0, n, 2n, ...) it recomputes the study from a fresh state through the SDK batch contract
  (`IndicatorDefinition::compute`) in its own thread and compares with `plots_agree` (NaN positions equal,
  relative tolerance 1e-9, no infinities, plot ids/order/lengths exact). A mismatch yields a `ReviewFinding` with
  `approved = false` and the first mismatch detail; the rejected result is excluded from `results`. This
  independent-agent check guards handoff corruption (tested by injecting a corrupted plot); formula independence
  rests on the Python golden reference because built-in batch `compute` shares the incremental state code.
- **Retries, timeouts, fallback:** an error outcome or a timeout (per-attempt deadline enforced by the
  orchestrator) is logged and retried up to `max_retries` times. When attempts are exhausted, the item goes to
  the single-worker fallback: the orchestrator thread runs it as `single-fallback` (counted as one more attempt).
  If every worker is stuck on timed-out attempts, remaining items are also handed to the fallback; reviewer or
  worker spawn failure runs all admitted items inline with the same review policy. `fallback_to_single` is true
  whenever any item used that path.
- **Logs:** `AgentLogEntry { agent_id, role: Producer|Reviewer, task, started_ms, duration_ms, cost_units,
  attempts, outcome }` records every producer attempt (`ok`, `error: ...`, `timeout`) and every review
  (`approved`, `rejected: ...`). Producer/reviewer durations are measured wall-clock milliseconds; for `timeout`
  entries `duration_ms` is the configured `task_timeout_ms` deadline that expired (the hung thread itself keeps
  running until it returns). `SwarmReport` exposes `results`, `review_findings`, `errors`, `logs`,
  `total_cost_units`, `fallback_to_single` and `skipped_items`.
- **Default executor and injection:** `StudyExecutor` implements the public `SwarmExecutor` trait; producers run
  incremental states, reviewers run batch `compute`. `run_with_executor` accepts custom executors, which is how
  tests prove: a deliberately corrupted result is rejected by the reviewer; worker failures retry and then
  succeed through single-worker fallback; a slow first attempt times out and the retry runs on another worker;
  the work budget skips items that do not fit; reviewer sampling limits review frequency.
- **Single-agent baseline:** `ComputeSwarm::run_single(&items)` runs the same items, budget, retries and review
  policy sequentially on one producer (`single-producer` / `single-reviewer`) with no threads.

Limitation: std threads cannot be forcibly killed. A timed-out attempt's result is ignored when it eventually
arrives (the worker slot is released then), and timeout enforcement is by the orchestrator's wait deadline; the
default executor never hangs. Reviewer rejection records the finding and excludes the result; it does not
automatically re-produce the item.

## 6. Measured performance

Reference machine: AMD Ryzen 5 2600 (6 cores / 12 threads), Windows 10 Pro 22H2 build 19045, Rust 1.100.1
`x86_64-pc-windows-gnu`. Fixtures are synthetic bars from the deterministic LCG in the tests (seeds noted below).
No GPU, network, storage or debug logging is involved. Measurements come from tests; rerun with `--nocapture`.

### 6.1 10-study incremental step over 100k bars

Test `crates/ochart-indicators/tests/incremental_perf.rs`: 100,000 synthetic bars (seed `0x123456789ABCDEF0`,
gaps/zero-volume bars included), studies SMA(20), EMA(20), VWAP(utc_day), Bollinger(20, 2.0), RSI(14), MACD(12, 26,
9), ATR(14), Stochastic(14, 3, 3), Volume(20) and RSI(7). Initial full build, then 400 appended closed bars
(seed `0xFEEDFACECAFEBEEF`) with all 10 studies applied per new bar, then 300 forming-bar revisions.

| Measurement (release) | Full build (10 x 100k) | Incremental step per new bar (10 studies) | Forming revision step (10 studies) |
|---|---|---|---|
| total over steps | 41.88 ms | 33.726 ms over 400 bars | 12.005 ms over 300 revisions |
| average | - | 0.08432 ms | 0.04002 ms |
| p50 | - | 0.05320 ms | 0.03340 ms |
| p95 | - | 0.06120 ms | 0.04330 ms |
| p99 | - | 0.11310 ms | 0.13250 ms |
| max | - | 12.58360 ms (single OS scheduling outlier) | 1.22070 ms |

(Two release runs gave full build 41.88/53.62 ms, incremental average 0.08432/0.08126 ms, forming average
0.04002/0.03674 ms; run-to-run variation on a shared desktop is expected.)

| Measurement (debug) | Full build (10 x 100k) | Incremental step per new bar (10 studies) | Forming revision step (10 studies) |
|---|---|---|---|
| average | 478.22 ms | 0.23597 ms | 0.21716 ms |
| p50 | - | 0.18670 ms | 0.18990 ms |
| p95 | - | 0.31410 ms | 0.32690 ms |
| p99 | - | 0.48470 ms | 0.61400 ms |
| max | - | 13.48330 ms | 2.49120 ms |

Budget check: the incremental step test asserts average and p95 <= 10 ms per new bar for all 10 studies over
100k bars; measured release average is 0.084 ms (p95 0.061 ms), about two orders of magnitude inside the budget.
The release max of 12.58 ms is a one-off scheduler outlier in a single sample and is reported honestly rather than
trimmed; the p99 is 0.113 ms.

### 6.2 Swarm vs single-agent benchmark (10 studies x 100k bars)

Test `swarm_vs_single_benchmark_ten_studies_100k_bars` in `crates/ochart-indicators/tests/swarm_tests.rs`:
10 studies x 100,000 synthetic bars (seed `0xBEEF`) computed with the built-in executor, every result independently
recomputed and reviewed. Workers: `min(available_parallelism, 6) = 6` on the reference machine (12 logical CPUs);
`max_retries = 1`, `reviewer_sample = 1`; both runs cost 2,000 work units (1,000 produce + 1,000 review).

| Build | Swarm elapsed | Single-agent elapsed | Speedup |
|---|---|---|---|
| release (run 1) | 58.97 ms | 130.27 ms | 2.21x |
| release (run 2) | 64.21 ms | 135.18 ms | 2.11x |
| debug | 580.76 ms | 1066.42 ms | 1.84x |

The swarm overlaps producer work across up to 6 threads while the single reviewer thread verifies results as
they arrive; the reviewer is a single agent and its serial verification bounds the speedup below the core count.
Results from both runs are required to agree within 1e-12, and both reports must contain 10 approved results with
identical cost units. Timing varies with machine load; assertions cover correctness, budget and cost only.

## 7. Test map

| Test target | Coverage |
|---|---|
| `crates/ochart-sdk` unit tests + doctest | Input/plot/descriptor validation, settings defaults/getters/validation, output validation, contract doc example. |
| `builtins/*` unit tests | Hand-computed values, warmup indices, invalid settings and degenerate cases for every study, primitive windows, reset/snapshot independence. |
| `runtime` unit tests | Cache reuse, incremental append, history replacement, forming preview cache, LRU eviction, queue backpressure, supersede cancellation, token cancellation rollback, invalidation, invalid requests, `Send`. |
| `tests/golden_fixtures.rs` | Python reference fixtures within 1e-8, embedded fixtures match disk, 9-study coverage, descriptor metadata, hand-pinned vectors, invalid settings. |
| `tests/property_tests.rs` | Deterministic PRNG properties: incremental stream == batch within 1e-9; runtime parity across random append/forming/gap/refetch/truncation sequences for all 9 studies with default and alternate settings; queued jobs == direct apply. |
| `tests/incremental_perf.rs` | Measured 10-study incremental step and forming revision timing over 100k bars with budget assertion. |
| `tests/swarm_tests.rs` | Orchestrator/reviewer flow, corrupted-result rejection, retries, timeout + retry on another worker, single-worker fallback, work budget skip, reviewer sampling, single baseline equality, plots_agree strictness, swarm-vs-single benchmark. |
