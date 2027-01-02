# Toolbar density, fit and DPI scaling — baseline evidence

Issue #237. **Baseline:** v0.3.1, dev build of worktree `237-research` (`main` @ `ad44ef5c`), launched as `electron .`, 2027-01-02. Hardware: AMD Ryzen 5 2600, 11.93 GiB RAM, Windows 10 Pro 22H2 x64, Radeon RX 570 + Parsec Virtual Display Adapter + Virtual Display Driver.
**Probes (local, untracked):** `docs/research/probes/dpi-probe.mjs` → `research-scaling.json`; `docs/research/probes/dpi-force-probe.mjs` → `research-force-dpr.json`; geometry at 1280x720 also in `research-clicks.json`. Screenshots: `bench/out/research-*.png`.

Three measurement methods were used, labelled in each table:

1. **Viewport sizing** (`page.setViewportSize({width,height})` at DPR 1) — the same method the existing E2E uses; shows layout fit at exact pixel sizes.
2. **Real Electron DPI launch** (`--force-device-scale-factor=1 | 1.25 | 1.5`, `--disable-gpu`, fresh profile) — the actual window the app creates on this host, including Chromium's DPR and canvas backing store. This is the strongest evidence here for scaling.
3. **CDP device-metrics emulation** (`Emulation.setDeviceMetricsOverride`) — used to probe smaller CSS viewports at DPR 1.25/1.5 (e.g. 1366x768 physical at 125% → 1092x614 CSS px) and DPR-only changes. It emulates the renderer, not Windows itself.

## 1. Real Electron DPI launch at default window size

Launched with explicit `--force-device-scale-factor` (no viewport override). Note: without any flag the app on this host reports **DPR 1.25** (Windows display scaling appears to be 125%; first run of the DPI probe without the flag: DPR 1.25, inner 1426x762, outer 1440x824, `screen` 1536x864). The earlier statement in `docs/evidence.md` that `--force-device-scale-factor` did not change Chromium's reported DPR was **not reproduced** in this dev-tree launch: it did change DPR and the canvas backing scale.

| Flag | DPR | Outer window | Inner viewport | Top bar (11 buttons) | Drawing rail (31 buttons) | Controls below the fold | Status bar in view | Canvas CSS → backing (px per CSS px) | Document overflow |
|---|---|---|---|---|---|---|---|---|---|
| `=1` (100%) | 1 | 1440x900 | 1422x827 | clientW = scrollW = 1422; no clipping | clientH 755 / scrollH 755 | none | yes | 1112x755 → 1112x755 (**1.0×**) | none |
| `=1.25` (125%) | 1.25 | 1440x824 | 1426x762 | clientW = scrollW = 1426; no clipping | clientH **681** / scrollH **708** (clientW 32 vs scrollW 36 → scrollbar) | **1**: `Delete selected drawing (Delete)` | yes | 1116x690 → 1395x863 (**1.25×**, crisp) | none |
| `=1.5` (150%) | 1.5 | 1280x688 | 1268x630 | clientW = scrollW = 1268; no clipping | clientH **549** / scrollH **699** (clientW 33 vs scrollW 36) | **7**: `Magnet`, `Lock all drawings`, `Hide all drawings`, `Undo`, `Redo`, `Drawing properties`, `Delete selected drawing` | yes | 958x558 → 1437x837 (**1.5×**, crisp) | none |

- The canvas backing store scales with DPR at startup (`canvas.width / CSS width` = 1.25 and 1.5), so there is no blur at real 125%/150% launch in this build.
- The top bar (11 buttons) fits at all three scales; the **drawing rail is the overflow problem**: it needs ~708 px of height (699 px at 150%) and is scrollable, hiding 1 action at 125% and 7 at 150% in the natural window.
- `screen.width × height` reported by Electron differed between runs (1920x1080, 1228x691, 853x480), reflecting this host's virtual display adapters plus the forced factor; treat those values as environment-specific, not as monitor dimensions.

## 2. Viewport sizes (exact CSS pixels, DPR 1) and emulated DPR viewports

| Cell | DPR | Viewport | Document overflow | Top bar | Rail clientH / scrollH | Controls below the fold | Status bar in view | Right panel | Canvas CSS → backing (px per CSS px) |
|---|---|---|---|---|---|---|---|---|---|
| 1280x720 | 1 | 1280x720 | none | 11 buttons, 1280 = 1280, no clipping | 639 / 708 | **3**: `Redo (Ctrl+Y)`, `Drawing properties`, `Delete selected drawing (Delete)` | yes (y 694, h 26) | 268 px | 970x648 → 970x648 (1.0×) |
| 1366x768 | 1 | 1366x768 | none | 11 buttons fit | 687 / 708 | **1**: `Delete selected drawing (Delete)` | yes | 268 px | 1056x696 → 1056x696 (1.0×) |
| 1920x1080 | 1 | 1920x1080 | none | 11 buttons fit | 1008 / 1008 | none | yes | 268 px | 1610x1008 → 1610x1008 (1.0×) |
| 1092x614 @1.25 (≈1366x768 physical at 125%) | 1.25 | 1092x614 | none | 11 buttons, 1092 = 1092, no clipping | 534 / 708 | **8**: `Short position`, `Magnet`, `Lock all`, `Hide all`, `Undo`, `Redo`, `Drawing properties`, `Delete selected drawing` | yes | 268 px | 782x542 → 978x678 (1.25×) |
| 1024x576 @1.5 (≈1536x864 physical at 150%) | 1.5 | 1024x576 | none | 11 buttons, 1024 = 1024, no clipping | 495 / 708 | **9**: `Long position`, `Short position`, `Magnet`, `Lock all`, `Hide all`, `Undo`, `Redo`, `Drawing properties`, `Delete selected drawing` | yes | 268 px | 714x504 → 1071x756 (1.5×) |

- Across every tested cell the page itself never overflows horizontally or vertically and the status bar stays inside the viewport; the top bar's 11 buttons never clip down to 1024 CSS px.
- The rail is fixed at 42 px wide and shows 31 buttons (24 drawing tools + Cursor, then Magnet, Lock all, Hide all, Undo, Redo, Properties, Delete). It only fits without scrolling at 100% scaling in the default window and at 1920x1080.
- **DPR-only change without a CSS resize:** in CDP emulation, switching 1280x720 from DPR 1 → 1.25 → 1.5 without changing the viewport left the canvas backing at 970x648 (1 px per CSS px) while `devicePixelRatio` reported 1.25 / 1.5. Once the CSS viewport changed under DPR 1.25/1.5, the canvas backing became CSS × DPR. Real startup at forced DPR is crisp (table 1); moving a window between monitors of different scaling was **not tested on real monitors**, so whether a DPR-only change leaves the canvas soft is unverified (emulation suggests the canvas only rescales when its CSS size changes).

## 3. Screenshots (local, untracked, in `bench/out/`)

- `research-baseline-1280x720.png` — default live pane, right panel open, rail scrolled to top (the overflow is visible as a rail scrollbar).
- `research-baseline-4chart-1280x720.png` — 4-chart layout after 2 clicks.
- `research-scale-1280x720-dpr1.png`, `research-scale-1280x720-dpr1.25.png`, `research-scale-1280x720-dpr1.5.png`, `research-scale-1092x614-dpr1.25.png`, `research-scale-1024x576-dpr1.5.png`, `research-scale-1366x768-dpr1.png`, `research-scale-1920x1080-dpr1.png`.
- `research-force-dpr-1.png`, `research-force-dpr-1.25.png`, `research-force-dpr-1.5.png` — real Electron launch at each DPR.
- `research-p3-10k-nogpu.png`, `research-p3-10k-studies-nogpu.png`, `research-p3-100k-nogpu.png` (and `-gpu` variants) — 10k/100k CSV bars with and without SMA/RSI.
- `research-import-live-mix.png` — evidence for #248 (chart crushed after CSV import on a live pane).

None of these images are committed (markdown only in `docs/research/`).

## 4. What could not be measured / limits

- **Windows display settings were not changed.** The host's virtual display setup (Parsec/Virtual Display + Radeon RX 570) is not a physical multi-monitor desk. Scaling was driven by Electron's `--force-device-scale-factor` and by CDP emulation, with `--disable-gpu`.
- **Mixed-DPI multi-monitor dragging** was not tested (moving the window between monitors); the DPR-only emulation result above is the only signal.
- **Packaged exe DPI behaviour** was not measured (dev-tree launch only).
- **Touch/high-contrast/narrator/text legibility** was not evaluated here; only pixel geometry (status bar font 11 px, top bar 46 px tall, rail 42 px wide, right panel 268 px) is recorded. Accessibility review stays with the UI work (#233) and the manual M9 checklist.
- **After-fix table:** re-run `node docs/research/probes/dpi-probe.mjs` and `node docs/research/probes/dpi-force-probe.mjs` after #233 lands; the expected outcome is no below-fold controls in the rail at 1280x720, 1366x768 and 125%/150% scaling, and no rail scrollbar.

## 5. Baseline vs after (fit)

| Cell | Baseline below-fold rail controls | After |
|---|---|---|
| Real launch 100% (inner 1422x827) | 0 | TBD |
| Real launch 125% (inner 1426x762) | 1 | TBD |
| Real launch 150% (inner 1268x630) | 7 | TBD |
| Viewport 1280x720 | 3 | TBD |
| Viewport 1366x768 | 1 | TBD |
| Viewport 1920x1080 | 0 | TBD |
| Emulated 1092x614 @1.25 | 8 | TBD |
| Emulated 1024x576 @1.5 | 9 | TBD |
| Document overflow (any cell) | none | TBD |
| Top-bar clipping (any cell ≥ 1024 CSS px) | none | TBD |
