# ADR 0002 - Rendering and UI feasibility spikes (M0)

- **Status:** Accepted - all three M0 spikes passed on 2026-12-25: Spike A (Direct3D 11 100k-candle renderer, issue #3), Spike B (own UI primitives and text input, issue #4/#15) and Spike C (TLS WebSocket, issue #5/#18)
- **Deciders:** OChart owner (plan v2.0 approved 2026-12-25; D2 Direct3D 11 path validated by this spike)
- **Related:** plan M0 decision gate; issues #3, #4, #5; ADR 0001 (crate boundaries and foundation allowlist)

## Context

Plan v2.0 commits OChart to a native Windows desktop app with its own 2D renderer on Direct3D 11 behind the `ochart-gfx` contracts (D2, D7) and to validating the risky primitives before M1 investment. The M0 decision gate for Spike A is: 100,000 candlesticks plus labels render and pan/zoom at frame-time p95 <= 16.7 ms with frame-gap p95 <= 50 ms at 1920x1080 on the reference machine, with a working release HLSL compile path. If the budget is missed, this ADR must name the bottleneck and remedy before M1 starts.

This ADR records all three spikes: Spike A (Direct3D 11 renderer, below), Spike B (own UI primitives and text input, issue #4, delivered with the platform/text workstream #15) and Spike C (TLS WebSocket, issue #5, delivered with the net workstream #18; detailed record in [0002-spike-c-net.md](0002-spike-c-net.md)).

## Spike A implementation (issue #3)

| Piece | Location | What it does |
|---|---|---|
| Native window | `ochart-platform-windows` (`window.rs`) | Registers a Win32 window class, creates an overlapped or borderless popup window at per-monitor-v2 DPI awareness, translates resize, wheel, pointer and key messages into events, and exposes only an opaque `isize` handle outside the crate. |
| DirectWrite labels | `ochart-text-directwrite` (`labels.rs`) | Rasterizes ASCII/numeric tick labels as DirectWrite glyph runs into an opaque BGRA bitmap strip through a cached `IDWriteBitmapRenderTarget`, then reads the pixels with `GetDIBits`. Text is grayscale-antialiased and laid out at the window pixels-per-DIP value. |
| Direct3D 11 backend | `ochart-gfx-d3d11` (`renderer.rs`, `shader.rs`, `candle.hlsl`) | Creates a hardware D3D11 device with feature level 11.1 or 11.0, a two-buffer BGRA8 `DXGI_SWAP_EFFECT_FLIP_DISCARD` swap chain, render target, dynamic constant/vertex buffers, point sampler and scissor-enabled rasterizer state. |
| Pipeline | `candle.hlsl` | One `DrawInstanced(12, 100000, 0, 0)` call renders all 100,000 candles. Each instance is 20 bytes (index, open, high, low, close); 12 vertices per instance expand into a body and wick quad in the vertex shader. Camera ranges and plot/viewport rectangles are constant-buffer data, so pan/zoom changes uniforms only. Grid lines use a second line-list pipeline; axis-strip textures use a third textured-quad pipeline. |
| App wiring | `apps/ochart` (`cli.rs`, `spike_a.rs`) | `ochart spike-a` opens the interactive window (wheel zoom anchored at the cursor, left-drag pan, Esc/close exit, resize). `--benchmark` runs a fixed auto pan/zoom sequence and prints percentiles; `--simulate-device-loss-at <frame>` exercises teardown and rebuild. |

HLSL is embedded with `include_str!` and compiled at runtime from `d3dcompiler_47.dll` through `D3DCompile` with `D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3 | D3DCOMPILE_WARNINGS_ARE_ERRORS` in every profile, including release. This machine has no Windows SDK `fxc`/`dxc`; runtime compilation via the system DLL is the demonstrated release path. A unit test compiles all six entry points inside `cargo test` without requiring a GPU or window.

The `windows` crate is used at version 0.101.0 with `default-features = false` and the `std` feature only, in the three approved backend crates. The default `windows-core/proc-macros` helpers would add `windows-implement`/`windows-interface` -> `syn 2` -> `unicode-ident`, whose `Unicode-3.0` license is outside the D8 allowlist. Without proc macros the dependency graph stays inside the existing allowlist (MIT/Apache-2.0) and `cargo deny` passes unchanged.

The boundary source scan was tightened so a platform token such as `windows::` only matches at an identifier start. This stops the approved internal import `ochart_platform_windows::NativeWindow` from a false positive while still rejecting raw `windows::` use in non-backend crates; a unit test covers both cases.

## Reference environment and method

- **Machine:** reference machine - AMD Ryzen 5 2600 (6C/12T), ~12 GB RAM, Radeon RX 570, Windows 10 Pro 22H2 x64, 1920x1080 display, Windows display scaling 125% (`dpi_scale = 1.25`), Rust 1.100.1 `x86_64-pc-windows-gnu`, release profile (`cargo xtask build`).
- **Scene:** 100,000 synthetic candles from fixed seed `0x0C4A_2026_0000_0001`, rendered in a 1920x1080 borderless window. All 100,000 instances are submitted every frame. The benchmark camera starts at fit-all and applies wheel zoom (+24 per frame for the first half, -24 per frame for the second half) at a moving cursor plus a sinusoidal pan every frame, so camera ranges, tick positions and both DirectWrite axis strips change every frame.
- **Measurement:** `ochart spike-a --benchmark` measures frame time from loop start through event pump, layout, tick calculation, DirectWrite strip rasterization, texture upload, GPU submission, `Present` and completion. In uncapped mode (`Present(0, 0)`) an event query is waited on after each present so frame time includes GPU completion. Frame gap is the interval between consecutive frame starts. Percentiles are nearest-rank. Phase timings use the same recorder.
- **Output:** stdout report with adapter, feature level, bytecode bytes, candle count, resolution, DPI scale, present mode and timings.

## Results - Spike A

### Uncapped render budget (primary run, 300 frames)

Command: `ochart spike-a --benchmark` (defaults: 1920x1080, uncapped with GPU event sync, 300 frames).

```text
adapter: Radeon RX 570 Series
feature_level: 11.1
shaders: embedded HLSL compiled at runtime via d3dcompiler_47.dll (strict + opt3 + warnings-as-errors), 5720 bytecode bytes
candles: 100000 instanced (12 vertices/candle, one DrawInstanced call, every instance submitted every frame)
resolution: 1920x1080
dpi_scale: 1.25
present_mode: uncapped (sync interval 0, GPU event synced per frame)
frames_requested: 300
frames_measured: 300
frame_ms: p50=1.908 p95=3.777 p99=7.103 max=12.116
gap_ms: p50=1.912 p95=3.848 p99=8.409 max=12.118
phases_ms: labels p50=1.359 p95=2.087; upload p50=0.181 p95=0.356; gpu_present p50=0.205 p95=1.348
budget: frame_p95<=16.7ms=true, gap_p95<=50ms=true
device_losses_recovered: 0
simulated_device_loss_at: none
```

Repeated 300-frame uncapped runs on the same build produced frame p95 between 3.8 ms and 7.7 ms and gap p95 between 3.8 ms and 7.8 ms; slower runs on the shared desktop had isolated max outliers up to 25.4 ms while the 95th percentile stayed below 8 ms. The criterion is met with margin: frame-time p95 3.78 ms <= 16.7 ms and frame-gap p95 3.85 ms <= 50 ms.

### Phase breakdown and bottleneck note

The dominant per-frame CPU cost is regenerating both DirectWrite axis strips (p50 1.36 ms, p95 2.09 ms), mostly glyph-run rasterization plus the `GetDIBits` copy of the 95x1045 price strip and 1825x35 time strip. Texture upload is small (p50 0.18 ms). GPU submit, present and GPU completion are p50 0.21 ms, with a scheduling/GPU tail to p95 1.35 ms.

Remedy for M1: replace per-frame strip regeneration with a cached glyph atlas and dirty-region label quads so pan/zoom only rebuilds changed text quads instead of rasterizing whole strips. This is the planned production text path; it is not required to pass the M0 budget.

### Vsync-cadence observation (informational, 120 frames)

Command: `ochart spike-a --benchmark --frames 120 --vsync`.

```text
frame_ms: p50=16.659 p95=17.628 p99=26.575 max=29.854
gap_ms: p50=16.666 p95=17.998 p99=26.576 max=29.855
phases_ms: labels p50=1.586 p95=2.424; upload p50=0.205 p95=0.515; gpu_present p50=14.389 p95=15.783
budget: frame_p95<=16.7ms=false, gap_p95<=50ms=true
```

Vsync locks the median to the 60 Hz refresh (16.66 ms) but Windows/DWM scheduling and occasional missed vblanks push the 95th percentile to 17.6 ms and the 99th to 26.6 ms on this shared desktop. The frame budget is therefore evaluated in uncapped mode with per-frame GPU synchronization, which measures render capacity rather than display-refresh quantization; the uncapped p95 of 3.78 ms shows the scene fits inside a 16.7 ms frame. Vsync pacing and presentation mode for the production app remain M1 work.

### Device-lost handling

`Renderer::recover` consumes the renderer, drops every DXGI object before constructing the replacement (a flip-model swap chain keeps exclusive use of the window until released), then rebuilds device, swap chain, pipelines, sampler, query and immutable candle buffer. `Present` and resize errors map `DXGI_ERROR_DEVICE_REMOVED`/`DXGI_ERROR_DEVICE_RESET` to a device-lost error carrying the device removed reason; the app rebuilds and continues.

Because there is no supported public D3D11 call to force a TDR, the recovery path is exercised by an injected teardown/rebuild at a chosen frame:

```text
ochart spike-a --benchmark --frames 90 --simulate-device-loss-at 30
spike-a: simulated device loss at frame 30; renderer rebuilt and recovered
frames_requested: 90
frames_measured: 89
device_losses_recovered: 1
budget: frame_p95<=16.7ms=true, gap_p95<=50ms=true
```

The recovery frame is excluded from timing; rendering continues for the remaining frames on the rebuilt device and swap chain. A real driver TDR was not forced in M0, so the `DXGI_ERROR_DEVICE_REMOVED`/`DXGI_ERROR_DEVICE_RESET` present/resize failure branch itself is not exercised end-to-end; a real driver-reset test (or a debug-layer fault-injection path) is recommended in M1.

### Visual and interaction verification

Manual/automated screenshot check on the release build, 1200x700 overlapped window:

- Fit-all view showed the full 100,000-candle synthetic series, grid lines, right-side price labels (800.00 to 1800.00) and bottom time labels (01-07 to 03-04) with crisp Segoe UI text at the 1.25 DPI scale.
- After 36 wheel-up notifications at the plot center plus a 120 px left-button drag posted to the chart window, the view zoomed and panned: axes updated to 860.00-910.00 and 00:50-06:40, candle bodies and wicks were clearly separated, and the process stayed alive until closed.
- Window resize was exercised separately by resizing the live chart window with `SetWindowPos` and confirming the process stayed alive and rendering continued.
- Drag pan, wheel zoom anchor math, synthetic OHLC validity, tick ranges, time formatting and nearest-rank percentile math are covered by unit tests.

## Decision - Spike A

**Spike A passes.** The Direct3D 11 device + DXGI flip-model swap chain + own HLSL pipeline on the pinned `x86_64-pc-windows-gnu` toolchain renders and animates 100,000 instanced candles with grid and DirectWrite axis labels well inside the 16.7 ms render budget at 1920x1080. The release HLSL compile path (runtime `D3DCompile` from `d3dcompiler_47.dll`, strict + optimized + warnings-as-errors) works. Crate boundaries hold: Win32, DirectWrite and Direct3D/DXGI calls remain in their approved backend crates; `apps/ochart` stays `#![forbid(unsafe_code)]` and only uses safe APIs.

Carry into M1: define the real `ochart-gfx`, `ochart-text` and `ochart-platform` contracts and replace the spike-shaped APIs; build the glyph atlas and text layout service; decide whether release shaders stay runtime-compiled or are precompiled in CI with a pinned compiler; add a real TDR/driver-reset test if practical.

## Spike B - own UI primitives and text input (issue #4; delivered with platform/text workstream #15)

**Pass.** The M1 platform/text contracts (merged in PR #35) were exercised through the headless proof test `cargo test -p ochart-text-directwrite --test spike_b_proof -- --nocapture` on the pinned toolchain:

```text
spike-b proof: dpi=100% style_px=13.0 line_height=17.29 advance=82.16 raster=97x32 ink=315 soft=211 clicked_caret=5 selection_px=1161 split=0.63
spike-b proof: dpi=150% style_px=19.5 line_height=25.94 advance=123.25 raster=144x46 ink=663 soft=465 clicked_caret=5 selection_px=2535 split=0.63
```

The proof is deliberately headless and depends only on the text crates so it runs on every CI runner; it renders into a software canvas and measures pixels. What it covers:

- Text input with our own text layout and DirectWrite rasterization: typing, a caret drawn at the byte-offset position, mouse click hit-testing to the caret, Shift+selection, selection replacement, and Ctrl+A/C/X/V handled against an in-proof clipboard buffer. The real OS clipboard round-trip (Win32 `CF_UNICODETEXT`) is covered separately by `ochart-platform-windows` tests. Caret, selection, line-height and advance geometry scale by 1.50 between 100% and 150% DPI (style 13.0 -> 19.5 px, line height 17.29 -> 25.94, advance 82.16 -> 123.25 px, raster 97x32 -> 144x46, antialiased `soft` pixels 211 -> 465, selection pixels 1161 -> 2535).
- A button, a splitter and focus rings with our own hit-testing: Tab/Shift+Tab focus cycle (TextInput -> Button -> Splitter), Enter/Space/mouse activation, splitter drag (0.63 ratio) and keyboard resize, Escape clearing selection then focus, and a visible focus ring on the focused widget with no ring when nothing is focused.
- Ellipsis and wrapping behavior in the text layout, plus the Win32 message pump translation of keys, text input (surrogate pairs, control-character suppression), mouse, wheel, focus, resize, DPI-change and Ctrl+punctuation shortcuts in `ochart-platform-windows` tests.
- Text is crisp at both scales: DirectWrite renders the requested physical pixel size directly (pixels_per_dip = 1.0, 19.5 px at 150%) with grayscale antialiasing instead of stretching a 100% bitmap.

Not covered in M0 (carried to M3/M8): the full widget toolkit (including caret blinking, undo/redo, mouse-drag selection and keyboard-only focus-visible ring policy), IME composition window placement, GPU-window screenshots, and a Windows UI Automation provider bridge (the semantics tree is built in `ochart-ui`; the UIA bridge is recorded as a gap until implemented). DirectWrite in `windows` 0.101.0 exposes no `DrawTextLayout` binding, so shaping is per-code-point with cached faces/metrics (no kerning/ligatures/complex shaping; documented in `docs/platform.md`).

## Spike C - TLS WebSocket connectivity (issue #5; delivered with net workstream #18)

**Pass.** `ochart-net` implements our own HTTP/1.1 and RFC 6455 WebSocket clients directly over Windows SChannel (`windows` 0.101.0), with server certificate chain, expiry and host-name validation active (`SCH_CRED_AUTO_CRED_VALIDATION`, target host passed to `InitializeSecurityContextW`; no insecure escape hatch). No `rustls` or other new runtime crate was added.

Opt-in live smoke command (outside the gate; not run in CI, output not committed as data):

```powershell
$env:OCHART_LIVE_SMOKE = "1"
cargo test -p ochart-net --test live_smoke --locked -- --ignored --nocapture
```

Observed on the reference machine on 2026-12-25 with Rust 1.100.1 `x86_64-pc-windows-gnu`:

```text
live smoke OK https url=https://data-api.binance.vision/api/v3/time status=200 bytes=28 elapsed_ms=410
live smoke OK websocket url=wss://data-stream.binance.vision/ws/btcusdt@kline_1m kind=text frame_bytes=329 kline_json=true symbol=BTCUSDT elapsed_ms=914
```

A negative hostname test (`live_tls_rejects`) connects to a keyless host with a wrong target name and is rejected with `SEC_E_WRONG_PRINCIPAL (0x80090322)`, proving certificate host validation is active. Protocol details, mock-server tests (HTTP framing/redirects/caps and WebSocket framing/fragmentation/close/oversize paths) and limitations are recorded in [0002-spike-c-net.md](0002-spike-c-net.md) and ADR 0001.

## M0 decision gate

All three M0 spikes pass, so M1 may proceed: Spike A frame p95 3.8-7.7 ms across runs (<= 16.7 ms) and gap p95 3.8-7.8 ms (<= 50 ms) at 1920x1080 with 100k candles; Spike B text input caret/selection/clipboard/focus/button/splitter verified at 100% and 150% DPI; Spike C TLS WebSocket message received on the pinned toolchain. The uncapped (`Present(0,0)` + GPU event sync) convention is used for the Spike A frame budget; vsync cadence is recorded above and remains M1 presentation work.
