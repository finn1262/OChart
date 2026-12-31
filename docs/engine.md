# OChart engine and replay: public API guide

Status: M2 chart engine core (issue #17) and M7 replay primitives (issue #25). This document is
the reference for `ochart-engine`, `ochart-replay` and the additive `ochart-core::civil` /
`ochart-core::format` modules. It covers coordinates, data-space semantics, interaction, drawing
tools, golden snapshots, replay behaviour and recorded benchmark numbers.

```text
ochart-core  (std only)          bars, timeframes, civil time + IANA TZif, numeric formatting
   ^
   +-- ochart-replay             ReplayView, ReplayCursor, Speed, ReplayScheduler
   |
   +-- ochart-render             DisplayList, Color/Point/Rect, TextStyle, Renderer, CPU raster
          ^
          |
       ochart-engine             Chart, panes, scales, ticks, renderers, interaction, drawings
```

## 1. Crate boundaries

| Crate | Dependencies | Role |
|---|---|---|
| `ochart-core` | none (std) | Bars/timeframes/keys; added `civil` (calendar math, TZif v2+ parser, POSIX TZ footer rules, bundled timezones, formatting) and `format` (prices, volumes, time helpers). Existing APIs and tests are unchanged. |
| `ochart-replay` | `ochart-core` | `ReplayView`, `ReplayCursor`, `Speed`, `ReplayScheduler`. No clock, thread or IO calls: callers pass monotonic millisecond readings. |
| `ochart-engine` | `ochart-core`, `ochart-render` | Chart model, scales, ticks, series and study renderers, crosshair, interaction, drawing geometry, display-list emission. No IO, OS, storage, network, UI or serde dependency. |

All three crates use `#![forbid(unsafe_code)]` and deny `missing_docs` through the workspace lints.
Engine types are plain Rust with public fields and constructors; the app/storage layers map
drawings and settings to their own serialized DTOs.

## 2. Coordinates and units

- **Display list / pixels:** window physical pixels, origin at the top-left, `x` right, `y` down.
  The engine never applies DPI scaling; the app passes physical-pixel bounds in `Chart::area` and
  physical-pixel pointer coordinates to every input method.
- **Chart area:** `chart.area` is the chart widget rectangle in window pixels. All display-list
  items are emitted in the same window coordinate space, so a chart placed at `Rect::new(260, 40,
  1200, 700)` renders at that offset and receives pointer events in window coordinates directly.
  A zero-width/height or non-finite area produces an empty display list.
- **Data space:** UTC epoch milliseconds (`i64`, bar open time) and prices (`f64`). Everything the
  user creates (drawings, crosshair readouts, legends) is expressed in data space; pixel
  coordinates are derived through a `PlotTransform`.
- **Pane layout:** `Chart::layout()` splits the area into top-level panes (see `4.2`). Inside a
  pane the right column is the price axis (`theme.axis_width`, default 68 px), the main plot is
  everything left of it, and the bottom-most pane reserves the shared time axis
  (`theme.time_axis_height`, default 24 px) across the plot columns. Adjacent panes are separated
  by `theme.pane_gap` (6 px) drag strips. The active pane is outlined in `theme.selection`.
- **Index space:** bar slot `i` covers the slot of width `bar_width` whose centre is
  `index_to_x(i)`. Closed bars occupy slots `0..n-1`; an optional forming bar occupies slot `n`.
  Fractional and out-of-range indices are valid and extrapolate linearly for drawings.
- **Time scale formula** (`total = total bar slots`, `last = total - 1`, `R = plot_left +
  plot_width`):

  ```text
  x(i)      = R - (right_offset + (last - i) + 0.5) * bar_width
  x_left(i) = R - (right_offset + (last - i) + 1.0) * bar_width
  i(x)      = last - ((R - x) / bar_width - right_offset - 0.5)
  ```

  `right_offset` is measured in bar slots: the newest bar slot ends `right_offset * bar_width`
  pixels left of the plot's right edge (default 6 slots). For an empty series `last = -1` so the
  mapping is still invertible. `bar_width` is clamped to `0.5..=80` px.
- **Time extrapolation for drawings:** `PlotTransform::time_to_index` maps a UTC time with
  `reference_index + (time - reference_time) / bar_step_ms`, where `reference_time` is the last
  bar slot's open time and `bar_step_ms` is the spacing of the last two bar slots (60 s fallback).
  `index_to_time` is the inverse (rounded to the nearest millisecond). This is how trendlines and
  rays extend into the right margin or before the first bar.
- **Irregular-time series (tick bars):** when `SeriesData::irregular_time` is true (the app sets
  it for tick timeframes via `SeriesData::with_irregular_time`), `PlotTransform::new` records
  the actual open time of every bar slot in `bar_times`. `time_to_index` then binary-searches
  the slot times and interpolates linearly between the two neighbouring bars (extrapolating
  before the first/after the last bar with the first/last adjacent step), and `index_to_time`
  inverts that piecewise-linear mapping; `time_to_x`, `x_to_time`, `anchor_to_point` and
  `point_to_anchor` inherit the mapping for drawings and the crosshair. Regular time series keep
  `bar_times = None` and the constant-step formula unchanged. `series_bar_step_ms` uses the
  average spacing for irregular series only as the tick-label granularity hint; time axis labels
  still tick on the first visible bar whose local time enters a new timezone bucket.
- **Data/time/pixel helpers:** `Chart::data_to_pixel`, `Chart::pixel_to_data`,
  `Chart::transform(pane)`; `PlotTransform` exposes `index_to_x`, `x_to_index`, `time_to_index`,
  `index_to_time`, `time_to_x`, `x_to_time`, `price_to_y`, `y_to_price`, `anchor_to_point` and
  `point_to_anchor`.

## 3. Quick start

```rust
use ochart_core::ClosedBar;
use ochart_engine::{
    Chart, ChartTheme, DrawingTool, InputModifiers, PlotKind, SeriesData, SeriesKind, StudyPlot,
};
use ochart_render::{Point, Rect, Renderer};

// 1. Build a series: closed bars plus an optional forming bar (provisional last slot).
let bars: Vec<ClosedBar> = load_bars();
let mut chart = Chart::new(
    Rect::new(0.0, 0.0, 1280.0, 720.0),
    SeriesData::new("BINANCE:BTCUSDT", SeriesKind::Candles, bars.clone()),
)
.with_theme(ChartTheme::dark());
chart.set_timezone("America/New_York"); // display only; stored times stay UTC

// 2. Add a study plot: Overlay draws in the price plot, OwnPane gets its own sub-plot.
let closes: Vec<f64> = bars.iter().map(ClosedBar::close).collect();
chart.panes[0].add_study(StudyPlot::overlay(
    "sma", "sma20", "SMA 20", PlotKind::Line, chart.theme.series[1], sma(&closes, 20),
));
chart.panes[0].add_study(StudyPlot::own_pane(
    "rsi", "rsi", "RSI", PlotKind::Line, chart.theme.series[2], rsi(&closes, 14),
));

// 3. Fit the view; replace calls to reset_view() with refresh_scales() when keeping zoom/pan.
chart.reset_view();

// 4. Feed pointer/wheel events (physical pixels) and react to returned events.
let event = chart.pointer_move(Point::new(640.0, 300.0), InputModifiers::NONE);
if let Some(info) = chart.crosshair_info() {
    println!("{:?} @ {:.2}", info.bar, info.price);
}
chart.set_drawing_tool(DrawingTool::Trendline);
chart.pointer_down(Point::new(200.0, 420.0), InputModifiers::NONE);
chart.pointer_down(Point::new(520.0, 260.0), InputModifiers::NONE); // trendline created + selected

// 5. Emit the display list and hand it to ochart-render.
let list = chart.build_display_list();
let mut renderer = Renderer::new();
let mut text = app_text_rasterizer(); // e.g. DirectWriteRasterizer bridged to TextRasterizer
let frame = renderer.build_frame(&list, 1280, 720, chart.theme.background, &mut text);
```

### Data updates and auto-fit

Auto price scales are fitted from **visible** bars (plus visible overlay study values) every time
the chart is laid out or a transform is built, so zooming in, panning, or appending bars never
needs a manual re-fit. `Chart::refresh_scales()` writes those fitted bounds back into each
auto-scale pane's `price_scale.min/max` (useful for tests or for app UI that shows the range).
Manual scales (`price_scale.auto == false`, set through `PriceScale::set_manual`, ctrl+wheel or
`PriceScale::zoom_at`/`pan_pixels`) are never overwritten. After replacing `pane.series.bars` the
app should call `refresh_scales()` (or simply rebuild) so stored bounds stay in sync; the rendered
output is correct even without it because layout re-fits ephemeral scales.

A forming bar (`SeriesData::forming`) is rendered as the last slot after closed bars, feeds the
last price, the crosshair, auto-fit and time axis, and never enters `bars`. When it closes, the
app pushes the closed bar and clears `forming`.

**In-place live updates (issue #71).** High-rate feeds must not rebuild `SeriesData` or clone
the closed history per update:

- `SeriesData::set_forming(forming)` replaces or clears the provisional forming slot in O(1).
- `SeriesData::push_closed(bar)` appends one closed bar in place (amortized O(1), never cloning
  `bars`). It refuses (returns `false`, no change) a bar whose open time is not strictly newer
  than the last closed bar, and it finalizes (clears) a forming bar at or before the new closed
  bar's open time so the closed bar replaces it exactly once.
- `SeriesData::extend_closed(&[ClosedBar])` appends closed bars strictly newer than the current
  last closed bar in order, stops at the first bar that is not newer, and returns how many were
  appended. Reserve headroom on `bars` when building a long-lived series so appends reuse the
  existing buffer.
- `Chart::append_live_bars(pane_index, closed, forming)` is the pane-level convenience: appends
  the closed bars in place, sets the forming bar and refreshes auto price scales once for the
  whole batch; returns the number of closed bars appended (0 for an unknown pane or no newer
  bars). Update the pane model, quote, alerts, cache and studies once around this call rather
  than per message.

## 4. Model reference

### 4.1 Data types

| Type | Key API |
|---|---|
| `SeriesKind` | `Candles` (default), `Ohlc`, `Line`, `Area`; `label()`, `default_volume()` (true for Candles/OHLC). |
| `SeriesData` | `new(key, kind, bars)`, `with_color`, `with_volume`, `with_forming`, `with_irregular_time(bool)`; fields `key`, `kind`, `bars`, `forming`, `color: Option<Color>`, `show_volume`, `visible`, `irregular_time`; helpers `len`, `is_empty`, `total_slots`, `sample_at(index)`, `last_sample`, `last_price`, `last_time`, in-place live update `set_forming(forming)`, `push_closed(bar) -> bool`, `extend_closed(&[ClosedBar]) -> usize`. |
| `BarData` | Flattened bar slot: `time`, `open`, `high`, `low`, `close`, `volume`, `forming`; `is_up()`, `nearest_ohlc(price)`. |
| `StudyPlot` | `new(study_id, plot_id, label, placement, kind, color, values)` plus `overlay(..)` / `own_pane(..)` convenience constructors and `with_visible`. `values` aligns with closed bars by index; NaN or missing entries mean "no value". `value_at(index)` returns only finite values. |
| `PlotPlacement` | `Overlay` (price plot, price scale) or `OwnPane` (sub-plot below the main plot grouped by `study_id`). |
| `PlotKind` | `Line`, `Histogram` (bars from zero), `Area` (line + translucent fill), `Dots` (3x3 px markers). |
| `PaneModel` | `new(id, title, series)`; fields `id: PaneId`, `title`, `series`, `studies`, `price_scale`, `time_scale`, `height_weight` (default 1.0); `add_study`, `remove_study(study_id) -> usize`, `own_pane_study_ids()`. |

### 4.2 Panes, own-pane sub-plots and layout

`Chart` owns `panes: Vec<PaneModel>`. Top-level panes stack vertically and split the available
height (area minus time axis and splitters) proportionally to `height_weight`. A water-filling
split pins panes below `MIN_PANE_HEIGHT` (72 px) to the minimum and redistributes the rest; when
the area is too short for every minimum the panes split equally.

Every pane is split internally like this:

- `main_plot`: full pane height when the pane has no own-pane studies; 65% with one own-pane
  study group; 55% with two or more groups (remaining height split equally).
- An **own-pane group** is the set of visible `OwnPane` plots sharing a `study_id`, in order of
  first appearance. Each group gets its own automatically fitted linear `PriceScale` (computed
  from its visible values; histogram/area groups include the zero baseline) and shares the pane's
  time scale. A study title (`study_id`) is drawn in the top-left corner of its sub-plot and its
  price axis column gets the same tick treatment as the main scale (up to 4 ticks). Hiding every
  own-pane plot of a study releases its sub-pane immediately and the main plot regains the
  height (`PaneModel::own_pane_study_ids` lists only visible own-pane plots).
- `price_axis` is the right column (`area.right - axis_width .. area.right`) of the main plot.
- `time_axis` is only attached to the bottom-most pane; it spans the plot columns.

`Chart::layout()` returns a `ChartLayout`:

```rust
pub struct ChartLayout {
    pub area: Rect,
    pub plots: Vec<PaneLayout>,   // one per pane, in order
    pub time_axis: Rect,          // bottom strip (plot width x 24 px)
    pub splitters: Vec<Rect>,     // panes - 1 drag strips
}
pub struct PaneLayout {
    pub pane_index: usize,
    pub pane_id: PaneId,
    pub bounds: Rect,               // full pane incl. axis column
    pub main_plot: Rect,            // excludes axis column and sub-plots
    pub price_axis: Rect,           // main plot's axis column
    pub sub_plots: Vec<StudyPaneLayout>, // { study_id, rect, scale }
    pub time_axis: Option<Rect>,
}
```

Helpers: `ChartLayout::pane_at(pixel)`, `main_plot_at(pixel)`, `plot_rect(index)`,
`splitter_at(pixel, tolerance)`, `in_plot_region(index, pixel)`. `Chart` mirrors the common ones
as `pane_at`, `splitter_at(pixel)` (3 px tolerance), `plot_rect`.

### 4.3 Time-scale synchronization

When `chart.sync_time` is true (default), wheel zoom, keyboard zoom, pan, `fit_time_all` and
splitter-independent time operations apply to every pane, and `with_panes` / `add_pane` copy the
primary pane's `TimeScale` into the others. Setting `sync_time = false` lets the active pane pan
and zoom independently (wheel over a pane zooms that pane). Time scales are plain values copied
between panes, not shared handles; mutating `pane.time_scale` directly is always allowed.

## 5. Scales, ticks and timezones

### 5.1 `PriceScale`

Fields: `auto` (default true), `min`, `max`, `log` (default false, kept in sync with `mode`),
`invert` (default false), `mode` (`PriceScaleMode::Regular` default; `Regular`, `Percent`,
`IndexedTo100`, `Logarithmic`), `padding` (default 0.08, the fraction of the data range added on
each side; clamped to `0..=0.5` when fitting).

- `PriceScale::new()`: auto, linear, `0.0..=1.0` placeholder until fitted.
- `PriceScale::manual(min, max) -> Option<Self>`: manual linear scale if finite and `max > min`.
- `set_manual(min, max) -> bool`: validates, sets `auto = false`; failure leaves the scale intact.
- `enable_auto()`: re-enables auto-fitting from visible data.
- `set_log(bool)` / `set_mode(PriceScaleMode)` / `set_invert(bool)` (and `with_invert`):
  logarithmic mapping, axis label mode and low-at-top inverted mapping.
- `display_label(price, decimals, reference) -> String`: formats tick, last-price and crosshair
  tags for the current mode. `Regular` and `Logarithmic` keep raw price labels; `Percent` and
  `IndexedTo100` format relative to `reference` (typically the pane's last close).
- `auto_fit(low, high)`: orders bounds, widens flat ranges, applies padding (in log space when
  `log` is set). Non-finite bounds reset to `0.0..=1.0`. With `log = true`, a low ≤ 0 is clamped
  to `high * 1e-3`; a range with `high <= 0` falls back to `0.01..=1.0`.
- `sanitized() -> (f64, f64)`: finite bounds with `max > min` (degenerate bounds are widened).
- `price_to_y(price, top, height) -> f32` / `y_to_price(y, top, height) -> f64`: higher prices map
  to smaller y unless `invert` is set (then low prices sit at the top); prices outside the range
  extrapolate beyond the plot. Non-finite prices map to the vertical midpoint. On a log scale
  non-positive prices map to the bottom edge (linear fallback whenever the effective bounds are
  not positive). Non-finite `top` is treated as 0; `height <= 0` returns `top` from `price_to_y`
  and the midpoint price from `y_to_price`.
- `zoom_at(anchor_y, factor, top, height) -> bool`: zooms around the price under `anchor_y`
  (`factor > 1` zooms in), and switches to manual mode. Works in log space for log scales and is
  bijective for inverted scales.
- `pan_pixels(delta_y, top, height) -> bool`: drags the content by `delta_y` px (positive = down)
  and switches to manual; correct for log scales because it converts through `y_to_price`, and for
  inverted scales because the top/bottom samples swap roles.
- `decimals_hint() -> u32`: `ochart_core::format::decimals_for_range(min, max)`.

Auto-fit range: visible bars (`TimeScale::data_range`) use `low/high` of each sample (forming
included); visible, finite `Overlay` study values extend the range. If no bar is visible (panned
past the data) the last bar's range is used; with no data the scale is left at its placeholder
range. Overlay values can therefore expand the scale; own-pane values never affect the main
scale.
### 5.2 `TimeScale`

Fields: `bar_width` (default 8 px, used clamped to `0.5..=80`), `right_offset` (default 6 slots,
used finite).

- `new()`, `with_bar_width(w)`, `safe_bar_width()`, `safe_right_offset()`, `visible_bars(w)`.
- `index_to_x(index, plot_left, plot_width, total_bars)`, `x_to_index(x, ..)`, `bar_left(i, ..)`.
- `visible_index_range(plot_width, total) -> (f32, f32)` (fractional indices at the plot edges)
  and `data_range(plot_width, total) -> Option<(usize, usize)>` (inclusive integer range of bar
  slots that intersect the plot, clamped to the series).
- `zoom_at(anchor_x, factor, plot_left, plot_width, total_bars) -> bool`: zooms around the bar
  under the cursor so the anchored index stays under `anchor_x` (unless clamped); returns false
  at the bar-width limits or for invalid input.
- `pan_pixels(delta_x, plot_width, total)` (drag right = older bars), `pan_bars(delta_bars, ..)`
  (positive = newer bars), `set_right_offset(offset, ..)`.
- **Right-offset bounds** (`offset_bounds`): when the series fills or overflows the plot the
  lower bound puts the oldest bar at the plot's left edge (`right_offset = visible - total`);
  when every bar fits with room to spare the oldest bar can be dragged to the right edge
  (`right_offset = -(total - 1)`). The upper bound pushes the newest bar to the left edge
  (`right_offset = visible - 1`). `fit_all(plot_width, total)` fits all bars to the width (clamped
  to the bar-width limits) and restores the default right margin.
- `TimeScale::data_range` returns `None` when no bar intersects the plot.

### 5.3 Ticks

`ochart-engine::ticks` exposes:

- `nice_step(raw) -> f64`: rounds up to `1`, `2`, `2.5` or `5` times a power of ten (non-positive
  or non-finite input returns `1.0`).
- `price_ticks(scale, top, height, max_ticks) -> Vec<PriceTick>` with `price`, `label` and `y`.
  Linear scales use nice steps with target count `max_ticks` (clamped to `2..=16`). If the
  coarse step would produce fewer than two ticks in range (common for tight ranges straddling
  zero) the density is doubled. Labels use `decimals_for_step(step)` (`"2.5"` has one decimal,
  `"100"` none) and grouped thousands. Log scales prefer `1/2/5` multiples per decade when
  between 2 and `max_ticks` fit (label decimals derived from the power of ten), otherwise fall
  back to linear nice steps positioned through the log mapping. The renderer asks for
  `floor(height / 28)` ticks clamped to `2..=10` (own-pane sub-plots use at most 4).
- `time_ticks(time, series, plot_left, plot_width, tz, max_ticks) -> Vec<TimeTick>` with `index`,
  `time` (UTC ms), `x` and `label`. The granularity is the smallest of
  `Second(1,5,15,30)`, `Minute(1,5,15,30)`, `Hour(1,2,4,6,12)`, `Day`, `Week`, `Month(1,3)`,
  `Year(1,2,5,10)` whose nominal duration is at least `max(bar_step, 48 px / bar_width * bar_step)`.
  Ticks do not require a bar to open exactly on a local boundary. Each local wall-clock reading
  is mapped to a bucket ordinal (`TimeGranularity::bucket_index`: calendar day/week/month/year
  or clock second/minute/hour in `tz`), and a tick is emitted on the first visible bar whose
  local time enters a new bucket compared with the previous bar (or one bar interval earlier for
  the first slot). This works for any display timezone offset, including half-hour offsets and
  DST shifts, and for bars opened at 00:00 UTC viewed in New York: daily bars get local-date
  labels, weekly buckets tick on the first bar whose local open is Monday, hourly bars in Tokyo
  or Kolkata tick on the bars entering each 6-hour local bucket, and intraday data with gaps
  across local days labels the first tick of the new day with a date prefix
  (`Mar 10 09:30`), replacing an adjacent last tick when needed. Labels: `HH:MM:SS` for seconds,
  `HH:MM` for minutes/hours, `%b %d` for days/weeks, `%b` (or `%b %Y` when the visible span is at
  least 300 days) for months and `%Y` for years. Ticks closer than 36 px to the previous tick
  are skipped as a safety net. `TimeGranularity` is public and unit tested directly (including
  `is_boundary`, which guards invalid hand-built months).

### 5.4 Civil time and bundled timezones (`ochart-core::civil`)

All timestamps stored anywhere remain UTC epoch milliseconds. Timezones are view-only and never
mutate data.

- Calendar math: `days_from_civil(year, month, day) -> i64`, `civil_from_days(days) -> (i64, u32,
  u32)` (Howard Hinnant's proleptic Gregorian algorithm, valid across eras), `is_leap_year`,
  `days_in_month`, `Weekday` (`Monday..=`Sunday`, `short_name`, `long_name`, `from_days`),
  `weekday_from_days`, `utc_parts(utc_ms) -> DateTime`, `DateTime` fields (`year`, `month`,
  `day`, `hour`, `minute`, `second`, `millisecond`, `weekday`).
- Pattern formatting: `DateTime::format(pattern)` / `format_datetime(&parts, pattern)` support
  `%Y %y %m %d %H %M %S %f %a %A %b %B %%`; `%z`, `%:z` and `%Z` expand to nothing without zone
  context. `TimeZone::format(utc_ms, pattern)` adds those tokens.
- `TimeZone`: `from_tzif(bytes)` parses TZif v1 (32-bit) and v2+ (64-bit second block) files with
  strict bounds checks, a binary search over transitions, the RFC 8536 initial-type rule, and a
  POSIX TZ footer parser/evaluator (`STDoffset[DST[offset],start[/time],end[/time]]`, `Mm.w.d`,
  `Jn`, `n` rules) for instants after the last explicit transition. Leap-second records are
  skipped (POSIX timestamps). An unparseable footer is ignored. `TimeZoneError` covers short
  data, bad magic, unsupported versions, invalid layout/type indices and bad abbreviations.
- `TimeZone::offset_at(utc_ms) -> i32` (seconds east of UTC), `abbreviation_at(utc_ms) -> &str`,
  `local_parts(utc_ms) -> DateTime`, `format(utc_ms, pattern)`.
- Bundled zones (public-domain IANA tzdata 2026f, compiled with upstream `zic -b fat`; see
  `crates/ochart-core/tzdata/README.md` for provenance and SHA-256 digests):
  `UTC`, `America/New_York`, `America/Chicago`, `America/Los_Angeles`, `Europe/London`,
  `Europe/Berlin`, `Asia/Tokyo`, `Asia/Shanghai`, `Asia/Kolkata`, `Australia/Sydney`.
  `TimeZone::bundled(name) -> Option<&'static TimeZone>` parses lazily once per process via
  `OnceLock`; `TimeZone::available()` lists the names; `TimeZone::utc()` is always available.
  `Chart::set_timezone` only accepts bundled names and `Chart::resolved_timezone` falls back to
  UTC for an unknown `chart.timezone` string.

### 5.5 Numeric formatting (`ochart-core::format`)

- `format_price(value, decimals)`: fixed decimals, comma grouping, half-to-even rounding, no
  negative zero, em dash `—` for non-finite values.
- `decimals_for_range(low, high)`: range `|high - low|` ≥ 100 → 2, ≥ 10 → 3, ≥ 1 → 4,
  ≥ 0.1 → 5, ≥ 0.01 → 6, ≥ 0.001 → 7, positive smaller → 8; reversed bounds are ordered
  automatically, and a zero or non-finite range falls back to 2.
- `decimals_for_step(step)`: minimal decimals that print the step exactly (up to 10).
- `format_volume(value)`: two decimals with `K/M/B/T` suffix at 1e3/1e6/1e9/1e12.
- `format_time_short(utc_ms, tz)` (`HH:MM`), `format_time_long(utc_ms, tz)` (`YYYY-MM-DD
  HH:MM`), `format_date(utc_ms, tz)` (`YYYY-MM-DD`).

## 6. Rendering and the display list

`Chart::build_display_list(&self) -> DisplayList` is pure and deterministic: the same chart state
produces the same item list, byte for byte. The engine never measures text; labels are aligned
with `TextAlign::Right/Center` inside fixed-width boxes and approximate widths are used only for
tag backgrounds and drawing hit-test boxes (`0.72 * font_px` per character). Text styles use
family `"Segoe UI"` with `theme.axis_font_px` (11 px) or the drawing's font size.
`Chart::display_list_for_frame(&mut self)` caches the non-crosshair base list behind a compact
allocation-free FNV fingerprint of chart/view/data state (including `SeriesData::revision`,
`StudyPlot::color` and exact `PartialEq` checks on theme, drawings, watermark, countdown,
timezone and pending preview) and appends only `build_crosshair_overlay()` plus
`build_chrome_display_list()` on hover, so moving the crosshair never rebuilds candles or study
plots; its output is byte-identical to `build_display_list()`. `refresh_scales()` and
`invalidate_display_cache()` invalidate the cache after in-place data/style replacements.

Paint order:

1. Chart background over `area`; time-axis background (skipped when the time axis is hidden).
2. For each pane: axis-column background (skipped when the price axis is hidden / zero width),
   main plot background - either the solid `pane_background` or, when `pane_gradient` is
   `Some((top, bottom))`, `GRADIENT_BANDS` (32) horizontal `Rect` bands interpolated top to
   bottom (no new display item type) - then the optional **watermark** on the primary pane
   (centered, sanitized single-line text up to 40 characters, bold `"Segoe UI"`, size derived
   from plot size and text length, drawn behind grid and candles), then when `show_grid` is
   true the vertical time grid (`grid_minor_color()`, skipped when equal to the plot
   background as in HC themes) and horizontal price grid (`grid_major_color()`, 1 px snapped to
   half-pixel coordinates); `grid_color: Some(c)` overrides both.
3. Clipped to the main plot: volume histogram, price series, overlay studies, last-price dashed
   line (only when `show_price_line` is true).
4. Price axis labels for the ticks (using `axis_text_color()`; skipping labels within 13 px of
   the last-price tag and labels whose 16 px band overlaps the countdown rect), the last-price
   tag (`bullish/bearish/neutral` fill with matching label colours, or `price_line_color` with
   a dark/white contrast label), the **candle-close countdown** directly beneath the tag (or
   flipped above it near the bottom edge; skipped when the plot is too short), the axis rule,
   own-pane sub-plots (background/gradient, horizontal grid, plots, study title, up-to-4 axis
   labels, axis rule) and the pane separator.
5. Time axis: top rule, divider, tick marks and centered labels (`HH:MM` etc. formatted in the
   display timezone, coloured `axis_text_color()`). Ticks come from the bottom-most pane that
   has bars, so an empty bottom pane does not blank the shared axis while upper panes show data.
   Labels within 24 px of a plot edge keep only their tick mark so centered text never overlaps
   its neighbour. When `show_time_axis` is false the strip reserves zero height.
6. Drawings of the primary pane (bodies clipped to the main plot) and the selected drawing's
   8x8 handles (drawn unclipped when within 8 px of the plot), then the pending creation preview
   on top of existing drawings.
7. Crosshair (skipped entirely when `show_crosshair` is false): 4-3 dashed vertical line on the
   snapped bar-slot centre (including extrapolated empty slots to the right of the last candle,
   clamped to the plot and to slot 0 on the left) and horizontal line at the (free or OHLC
   snapped) price, a price tag on the pane's axis column and a time tag (`YYYY-MM-DD HH:MM` for
   intraday bars, `YYYY-MM-DD` otherwise) on the shared time axis showing the slot time (bar
   open time for existing slots, extrapolated slot time for empty slots).
8. Pane splitter grips (24x4 rounded) and the active pane outline (`theme.selection`, 1 px inset
   rect).

Series rendering rules (design tokens in `docs/design/tokens.md`):

| Kind | Rendering |
|---|---|
| `Candles` | Body width `0.7 * bar_width` (≥ 1 px). Up (close > open): body fill `candle_body_up` (default `Color::TRANSPARENT`: on a solid background the body is filled with `pane_background` to keep the classic hollow look and cover grid lines; with `pane_gradient` the body is left unfilled so gradient bands show through), border `candle_border_up` (default bullish), wick `wick_up`. Down: fill `candle_body_down`, border `candle_border_down`, wick `wick_down` (defaults bearish). `theme.candle_parts` (all flags `true` by default) hides parts per direction: a hidden body removes the body rectangle (fill and outline) and keeps the wick and an outline-only border rect; a hidden border removes only the outline so a filled body rect without border remains (for the default hollow body with no explicit fill colour the solid-background path still emits a pane-background-filled rect without outline to mask grid lines, while a gradient background leaves it empty, matching the hollow look); a hidden wick removes the wick line. Doji (close == open): neutral colour; the neutral wick is drawn when either wick flag is on and the 1 px neutral body tick when either body flag is on (border flags do not apply to doji ticks). `Ohlc` bars also use `candle_border_up/down` and are not affected by candle part visibility. High-contrast themes use 2 px candle strokes. |
| `Ohlc` | Vertical high-low bar with left open tick and right close tick (length `0.3 * bar_width` clamped to `1.5..=6` px), bullish/bearish/neutral colour. |
| `Line` | Polyline through closes (and forming close) in `series.color` or `theme.series[0]`, width `theme.stroke_width` (1.5 px, 2 px HC). |
| `Area` | Same line plus a polygon filled down to the plot bottom with the line colour at alpha `0x30`. |
| Volume | When `show_volume` (default for Candles/OHLC): columns in the bottom 20% of the main plot, width `0.7 * bar_width`, scaled to the largest visible volume, `theme.volume_up` / `theme.volume_down` (`close >= open`). |
| `Line` plot | Polyline segments split at non-finite values; single visible points draw a 3x3 marker. |
| `Histogram` plot | Columns from the zero line (if zero is off-scale the renderer clips). |
| `Area` plot | Line plus translucent fill to the zero line clamped into the plot for own-pane plots, or to the plot bottom for overlays. |
| `Dots` plot | 3x3 px squares at finite values. |

Rendering is culled to the visible index range padded by one bar on each side, so the emitted item
count depends on the visible range rather than the series length. Non-finite coordinates and
degenerate rectangles are never emitted; the interpreter and rasterizer tolerate any remaining
degenerate geometry. Colours, metrics and styles come from `ChartTheme` (`dark()`, `light()`,
`high_contrast_dark()`, `high_contrast_light()`, `ThemeKind`), which mirrors the design tokens:
canvas/pane/axis backgrounds, borders, grid major/minor, axis/text colours, bullish/bearish/
neutral, last-price label colours, wick colours, volume colours, crosshair and label colours,
selection, handle fill, measure fill, drawing default, alert colours and an 8-slot study palette
(`series_color(slot)` wraps). Typography/metrics: `axis_font_px` 11, `label_font_px` 12, fixed
`axis_width` 68, `time_axis_height` 24, `pane_gap` 6, `stroke_width` 1.5 (2.0 HC),
`candle_stroke_width` 1.0 (2.0 HC), `grid_width` 1.0, `crosshair_width` 1.0.

**Chart appearance extensions (issue #58, additive with defaults preserving the four palettes
exactly):**

- `candle_body_up`, `candle_body_down`, `candle_border_up`, `candle_border_down`: split candle
  colours (defaults: transparent/hollow up body, bearish down body, bullish/bearish borders).
- `candle_parts: CandlePartVisibility` (issue #70; re-exported at the crate root): six boolean
  flags `body_up`, `body_down`, `border_up`, `border_down`, `wick_up`, `wick_down`, all
  `true` in `CandlePartVisibility::ALL` and `Default` (so all four built-in palettes and every
  existing golden render byte-identically). Helpers `body(up)`, `border(up)` and `wick(up)`
  read the flag for a candle direction. Hidden body -> no body rectangle (fill/outline omitted,
  border-only outline rect when the border stays visible); hidden border -> body fill without an
  outline; hidden wick -> no wick line; doji wick/tick follow the combined up/down switch of
  their part and ignore border flags; `Ohlc` bars are unaffected.
- `pane_gradient: Option<(Color, Color)>`: top-to-bottom gradient painted as 32 horizontal
  rectangle bands for the main plot and own-pane sub-plots; `None` keeps solid
  `pane_background`.
- `show_grid` + `grid_color: Option<Color>` (single override for horizontal and vertical lines).
- `show_crosshair` (crosshair lines/tags are not emitted when false).
- `show_price_axis` / `show_time_axis`: hidden scales reserve zero width/height in
  `compute_layout`; the plot expands into the freed space and every transform, hit test and
  drawing keeps using the layout rects. The axis rule and axis-fill rects are skipped when the
  column is empty.
- `axis_text_color: Option<Color>`: overrides tick label colour on price/time/own-pane axes
  (last-price/crosshair tag labels keep their contrast colour).
- `show_price_line`: hides the dashed last-price line, its tag and the countdown together.
- `price_line_color: Option<Color>`: overrides the last-price line and tag fill; the tag label
  picks dark `#0D1117` for light fills and white for dark fills by relative luminance.
- `Chart::watermark: Option<Watermark>` (`Watermark { text, color }`, `Watermark::new`,
  `sanitize_watermark_text`, `WATERMARK_MAX_CHARS` = 40): control characters/newlines become
  spaces, whitespace runs collapse, surrounding whitespace is trimmed and the text is capped at
  40 Unicode scalar values; empty text renders nothing. The watermark is drawn only in the
  primary pane's main plot, centered and behind grid/series.
- `Chart::countdown: Option<i64>` (remaining milliseconds supplied by the app clock each frame;
  the engine never reads a clock): drawn beneath the last-price tag inside the price axis
  column, flips above the tag when the tag is near the bottom edge, clamps/hides when the plot
  is too short, and is skipped with the last-price line. Tick labels overlapping the countdown
  band are suppressed. `format_countdown(remaining_ms) -> String` (module `countdown`, re-exported
  at the crate root) rounds positive remainders up to the next second and formats `MM:SS`
  (< 1 h), `HH:MM:SS` (1 h..1 day) or `Xd HH:MM` (>= 1 day; e.g. weekly `7d 00:00`); zero or
  negative remainders format `00:00`.

## 7. Interaction and `Chart` state

`Chart` public fields: `panes`, `active_pane`, `area`, `theme`, `drawings`, `selection`
(`Option<DrawingId>`), `drawing_tool`, `magnet`, `timezone`, `sync_time`, `watermark`
(`Option<Watermark>`) and `countdown` (`Option<i64>` remaining ms to the candle close, set by
the app every frame). The snap modifier is private: `set_snap_modifier(bool) -> bool` latches
whether the platform snap modifier (Ctrl, or Cmd on macOS) is held and immediately re-evaluates
the active point from its last raw pointer pixel; `snap_modifier()` reads it. Effective snapping
is `magnet || snap_modifier || modifiers.ctrl` on pointer events. Input methods return
`Option<ChartEvent>`:

| Event | When |
|---|---|
| `ActivePaneChanged(usize)` | A pointer press activated another pane. |
| `DrawingCreated(DrawingId)` | The active drawing tool completed a new drawing (already selected). |
| `DrawingSelected(Option<DrawingId>)` | Selection changed (clicking a drawing, clicking empty space, hiding the selected drawing). |
| `DrawingModified(DrawingId)` | A drawing moved/resized during pointer moves, and on pointer-up when the drag changed it. |
| `ViewChanged` | Drag pan, splitter drag, wheel zoom or ctrl+wheel price zoom changed the view. |

### 7.1 Pointer and wheel state machine

- `pointer_move(pixel, modifiers)`: while dragging, applies the drag (pan, splitter, move or
  resize a drawing). While a two-click tool has a pending start, updates the preview anchor
  (Shift constrains trendline/ray to 45°). Otherwise updates the hover crosshair. All drawing
  snapping goes through the single shared `snap_pixel(series, tf, pixel, enabled) ->
  SnapResult` path (`anchor`, `bar_index`, `snapped_to_ohlc`): when the effective snap
  (`magnet || snap_modifier || modifiers.ctrl`) is on and a bar slot lies under the cursor, the
  anchor uses the bar open time and the nearest open/high/low/close. Creation points, pending
  preview anchors (including the Shift 45° constraint) and the crosshair use it directly; handle
  resizes pass the snapped anchor to `resize_drawing_handle_to_anchor` (falling back to the raw
  pixel with `resize_drawing_handle` when free) so a snapped handle lands exactly on OHLC/bar
  time. Body drags compute anchors with `drag_move_anchors` from the press-time snapshot: free
  movement is the raw pixel delta from the press pixel (`translate_drawing` semantics), snapping
  lands the data-space grabbed point (`tf.point_to_anchor(press)`) on the nearest OHLC under the
  cursor and translates every anchor by the same data-space delta, preserving shape.
- `pointer_down(pixel, modifiers)`:
  1. Splitter hit (3 px tolerance) starts a splitter drag.
  2. Otherwise the pane under the pixel becomes active (`ActivePaneChanged` if it changed).
  3. Drawing tools act only inside the primary pane's main plot. One-click tools
     (`HorizontalLine`, `VerticalLine`, `Text`) create immediately and return
     `DrawingCreated`. Two-click tools (`Trendline`, `Ray`, `Rectangle`, `Fibonacci`,
     `Measure`): the first click arms a pending preview; the next click with the same tool
     completes the drawing (Shift constrains trendline/ray angles); clicking with a different
     tool restarts the preview. The tool stays active after creating a drawing so several can
     be drawn; switch to `Select` explicitly (or let the app do so on `DrawingCreated`).
  4. `Select`: first checks the selected drawing's anchor handles (radius 7 px), then hit-tests
     drawings from front to back (handle radius 7 px, body tolerance 6 px). A hit selects the
     drawing and starts a resize (handle) or move (body) drag. A body drag stores the raw press
     pixel, the grabbed data point and the drawing's anchors at press; each subsequent move and
     each snap-modifier change recomputes the anchors from that snapshot. A miss clears the
     selection and starts a pan drag when the pixel is in the main plot or an own-pane sub-plot.
- `pointer_up(pixel, modifiers)`: ends the drag, returns `DrawingModified` if a drawing actually
  moved/resized, and refreshes the hover crosshair at the release pixel.
- `set_snap_modifier(held)`: when the latched value changes, `reevaluate_snap` recomputes the
  active state from its last raw pointer pixel: a pending preview anchor (with its stored Shift
  flag), an active handle resize (with its stored Shift flag), an active body drag (from the
  press-time anchor snapshot) or the hover crosshair. Releasing the modifier therefore returns to
  free movement immediately without waiting for another pointer move, and pressing it mid-gesture
  snaps the active point; the drag or preview stays active and is neither committed nor lost.
  `set_magnet` uses the same re-evaluation when the flag changes.
- `pointer_leave()`: clears the crosshair; active drags and pending previews survive so pointer
  capture outside the widget keeps working. `cancel_pending()` discards a pending two-click
  preview (Escape); `cancel_interaction()` also cancels drags and the crosshair.
- `wheel(pixel, delta_y, modifiers)`: `factor = 1.1^(clamp(delta_y / 100, -5, 5))`. Without Ctrl
  the time scale zooms around the cursor x (clamped to the pane's plot) on the pane under the
  cursor, and on every pane when `sync_time` is set; the bar under the cursor stays under it.
  With Ctrl the price axis of the pane under the cursor zooms around the cursor y (inside the
  plot) and switches to a manual scale. With Shift the time scale pans horizontally by
  `notches * 24` px (positive = older bars) without zooming.
- Drag pan (`Select` on empty plot space) and `pan_by_pixels`: positive delta_x (drag right)
  moves the content right and reveals older bars by exactly `delta_x` px (1:1, no rounding
  drift); pointer capture in the platform layer keeps active drags running outside the chart.
  `pan_by_bars(delta)`: positive moves forward to newer bars. `zoom_by(factor)` zooms around the
  active pane's plot centre; `zoom_in` / `zoom_out` are 1.25 / 0.8 helpers for keyboard shortcuts.
- **Time-axis drag:** pressing on the bottom time axis starts a `TimeScale` drag anchored at the
  press x and press bar width; horizontal drag multiplies bar width by `exp(dx / 100)` (stretch
  right, compress left) with no horizontal pan, and dragging back to the press x restores the
  original width exactly. While (and shortly after) dragging, `time_axis_controls` shows the
  `- / + / Reset` buttons from `time_axis_control_rects()` / `time_axis_control_at(pixel)`.
- **Price-axis drag:** pressing on a pane's right price axis starts a `PriceScale` drag anchored
  at the press y using `effective_price_scale` as its start scale; dragging up stretches the
  scale (`exp(-dy / 100)` zoom factor around the press y), sets `auto = false` and leaves other
  panes' price scales independent.
- `fit_time_all()` fits all bars in every pane (copying the primary scale when `sync_time`);
  `jump_to_first()` / `jump_to_last()` place the oldest/newest bar at the plot edge;
  `toggle_auto_scale(pane)`, `toggle_log_scale(pane)`, `toggle_invert_scale(pane)` and
  `set_price_scale_mode(pane, PriceScaleMode)` drive the axis menu and keyboard shortcuts;
  `reset_view()` also re-enables auto price scales and refreshes them and hides time-axis
  controls.
- **Splitter drag:** `drag_splitter` converts the vertical pixel delta into new height weights
  for the two adjacent panes, keeping the lower pane at least `min(72 px, half the combined
  height)` and preserving the sum of their weights.

**Undo pattern for drawings:** call `let before = chart.snapshot_drawings();` before an
interaction, pass the returned `ChartEvent`s to the app, and push `(before, chart.snapshot_drawings())`
onto the undo stack when `DrawingCreated` / `DrawingModified` / `DrawingSelected` reports a
change. Undo/redo calls `chart.restore_drawings(snapshot)`; ids are preserved and the id
allocator advances past the highest restored id, so new drawings never collide with redo
snapshots. `delete_drawing` returns the removed `Drawing` as a convenience.

### 7.2 Crosshair and legends

- The crosshair is active while the pointer is inside a pane's **main plot** (axis columns,
  gutters and own-pane sub-plots clear it). The vertical line snaps to the centre of the
  nearest bar slot: `slot = round(x_to_index(x)).max(0)` for any series with at least one
  slot, so the left of the data clamps to slot 0 and slots `>= total_slots` are extrapolated
  empty slots to the right of the last candle. `CrosshairState` stores that slot, the prompt
  slot time (bar open time for an existing slot, `tf.index_to_time(slot)` for an empty slot),
  the raw pixel and the resolved price; `render_crosshair` draws the vertical line at
  `index_to_x(slot)` (clamped to the plot) and the time tag from the stored slot time. A series
  with no slots falls back to the raw cursor x and `x_to_time`. The horizontal line follows
  the cursor freely; when effective snapping (`magnet || snap_modifier || modifiers.ctrl`) is on
  and an existing bar slot lies under the raw cursor, the price snaps to the nearest of its
  open/high/low/close through the shared `snap_pixel` helper. Empty extrapolated slots have no
  candle and therefore stay free even with Ctrl. A free price tag carries a `+` prefix; an
  OHLC-snapped tag does not. Persistent sensitivity is `MagnetMode::{Off, Weak, Strong}`
  (`set_magnet_mode`, `magnet_mode`; the existing `magnet` bool maps to Off/Strong);
  `Weak` snaps only within `WEAK_MAGNET_PIXELS` (8 px) of an OHLC level, while Ctrl always
  engages `Strong` until released. The last raw pointer pixel is stored, so
  `set_snap_modifier` re-snaps or releases the crosshair price immediately without another
  pointer move.
- `Chart::crosshair_info() -> Option<CrosshairInfo>` returns `pane`, `bar_index` (the snapped
  slot, which may be `>= total_slots` for an extrapolated empty slot; `None` only for a series
  with no slots), `time` (bar time for an existing slot, extrapolated slot time for an empty
  slot), `price`, `bar: Option<BarData>` (`None` for an empty slot) and `snapped_to_ohlc`.
- `Chart::legend_info(pane_index) -> Option<LegendInfo>` returns the pane title/key, the hovered
  bar when the crosshair is over an existing slot of that pane, or the last bar otherwise
  (extrapolated empty slot, another pane or no crosshair), `change = close - open`,
  `change_percent` and every visible study plot with its value at that bar index (the latest
  bar index for empty slots/away, so the header, status strip and study legend return to the
  latest bar). `LegendPlot`: study/plot ids, label, value, colour, placement, kind.
- `pointer_leave()` (called by the app for pointer moves outside the chart, `Focused(false)`
  and the platform `MouseLeave` event) clears the crosshair so `crosshair_info` returns `None`
  and `legend_info` falls back to the latest bar.

## 8. Drawing tools

`DrawingTool`: `Select`, `Trendline`, `Ray`, `HorizontalLine`, `VerticalLine`, `Rectangle`,
`Fibonacci`, `Text`, `Measure`, `Circle`, `Path`, `Brush`, `LongPosition`,
`ShortPosition` (`ALL` 14 entries keeping the first nine rail indices stable, `DRAWING_TOOLS`
13 entries, `is_drawing`, `requires_two_clicks`, `is_one_click`, `is_path`, `is_brush`,
`is_position`, `has_variable_anchors`, `anchor_count` (minimum anchors: 0/1/2),
`max_anchors` (Path/Brush 64 = `PATH_MAX_ANCHORS`/`BRUSH_MAX_ANCHORS`),
`valid_anchor_count(count)`, `label`).

`LineStyle`: `Solid` (default), `Dashed`, `Dotted` with `ALL` and `label()`.

| Tool | Clicks | Anchors | Geometry and hit testing |
|---|---|---|---|
| `Trendline` | 2 | 2 | Segment between anchors; body within 6 px. Shift snaps the angle to 45° increments around the other anchor while creating/resizing. |
| `Ray` | 2 | 2 | Starts at anchor 0, passes through anchor 1 and extends past the plot (`ray_endpoint`); same Shift constraint. |
| `HorizontalLine` | 1 | 1 | Full-width line at the anchor price (hit within 6 px vertically and across the plot). Resizing changes only the price. |
| `VerticalLine` | 1 | 1 | Full-height line at the anchor time. Resizing changes only the time. |
| `Rectangle` | 2 | 2 | Opposite corners; filled with `style.fill_alpha`, bordered; hit inside or within tolerance of the edges. |
| `Fibonacci` | 2 | 2 | Retracement box between the anchors. Levels `0, 0.236, 0.382, 0.5, 0.618, 0.786, 1` (`FIBONACCI_LEVELS`) at `start + (end - start) * level`; horizontal lines across the anchor x-range (0.5 emphasised), labels `"<level> <price>"` right-aligned inside the box. Body hit inside the box or near the diagonal. `fibonacci_levels`, `fibonacci_price`, `fibonacci_level_price`, `fibonacci_prices`, `fibonacci_level_label`. |
| `Text` | 1 | 1 | Top-left anchored label. `text_bounds` estimates `(0.72 * font_px * max_chars + 10, font_px * 1.35 * lines + 6)`; empty text renders a muted `"(text)"` placeholder. `set_drawing_text` updates the content. |
| `Measure` | 2 | 2 | Box between anchors filled with `theme.measure_fill` plus a label with price delta, percent change, bar count and duration (`MeasureStats`, `measure_stats(drawing, bar_step_ms)` or `PlotTransform::measure_stats`). Rising moves use `theme.bullish`, falling moves `theme.bearish`. |
| `Circle` | 2 | 2 | Ellipse inscribed in the bounding rectangle between opposite-corner anchors. `ellipse_points(a, b, segments)` (`ELLIPSE_SEGMENTS` 48) returns the outline; `ellipse_contains(rect, pixel, tolerance)` expands both radii by `tolerance` for hit-testing. Rendered as a filled polygon plus outline (styled segments when dashed/dotted). Both anchors are editable handles. |
| `Path` | clicks | 2..=64 | Polyline through every clicked vertex with data-space anchors. Pending vertices live in `PendingCreate.points`; a click near the first/last vertex when two are placed, reaching 64 anchors, or `finish_pending()` (Enter) completes it; double-click works because the first click adds a vertex and the second is near that last vertex. Every vertex exposes a handle. |
| `Brush` | drag | 2..=64 | Freehand stroke sampled while dragging: `PendingCreate.points` starts with the press anchor and appends `preview_anchor` samples when the pointer is at least `BRUSH_SAMPLE_DISTANCE` (5 px) from the last sample (capped at 64). `pointer_up` adds the final pointer anchor and emits `DrawingCreated` when at least two anchors exist; a plain click discards the pending stroke. `handle_anchor_indices` returns only `[0, last]` for a Brush with more than two anchors (Path exposes all); body hit tolerance adds half the stroke width. |
| `LongPosition` | 2 | 2 | Anchor 0 = entry, anchor 1 = dragged target/stop price. `position_levels(drawing)` returns `PositionLevels { entry, target, stop, reward, risk, long }`; Long mirrors the target above and stop below the entry, Short the reverse (symmetric 1:1 reward/risk). Renders green reward and red risk fill rectangles (`fill_alpha`), outer/entry/target/stop lines, `REWARD`/`RISK` zone labels and a measure-style stats box; `measure_stats` also accepts position tools. |
| `ShortPosition` | 2 | 2 | Same geometry as `LongPosition` with target below and stop above the entry. |

Shared drawing behaviour:

- `Drawing` fields: `id`, `tool`, `anchors: Vec<DataAnchor>`, `style: DrawingStyle`,
  `text: Option<String>`, `locked`, `visible`. `Drawing::is_valid()` requires
  `tool.valid_anchor_count(anchors.len())` (exact count for fixed tools, 2..=64 for Path/Brush)
  and finite prices. `DrawingStyle`: `color: Option<Color>` (None = theme drawing/text colour),
  `width` (`0.5..=8.0`, default 1.5; HC forces at least 2), `fill_alpha` (default 46),
  `font_size_px` (`8..=48`, default 12), `line_style: LineStyle` (default `Solid`),
  `stroke_alpha: u8` (opacity multiplier, default 255 = opaque) and `show_labels: bool`
  (default true; controls Fibonacci level labels, measure/position stats/zone labels) with
  builder methods. `DrawingStyle::scale_alpha(alpha, opacity)`,
  `apply_opacity(color)`, `stroke_color(base)` and `fill_color(base)` multiply stroke, fill,
  label, selection and handle alpha by `stroke_alpha`.
- **Rendering styles:** `render_drawings` draws solid strokes as single `Line`/`Polyline`/
  `Rect` items (byte-identical to earlier goldens) and dashed/dotted strokes
  (`draw_styled_segment` / `draw_styled_polyline` / `draw_styled_rect_outline`: dash 8 px/gap
  5 px or dot 2 px/gap 4 px, bounded segment guard) for lines, rays, horizontal/vertical lines,
  rectangles, circles, paths, brushes and the selection outline; Fibonacci, measure and position
  labels are skipped when `show_labels` is false. Selected drawings paint in the opacity-scaled
  selection colour; handles are drawn only at `handle_anchor_indices(drawing)` (all anchors, or
  first/last for a Brush) with opacity-scaled handle fill/border.
- **Pending previews and completion:** `Chart::pointer_down` starts two-click previews as
  before, Path vertex collection and Brush drag capture; `pointer_move` appends Brush samples and
  updates the preview; `pointer_up` emits `DrawingCreated` for a Brush with at least two sampled
  anchors; `finish_pending() -> Option<ChartEvent>` completes a pending Path/Brush with at least
  two anchors and returns `DrawingCreated`, leaving incomplete previews and other tools
  untouched; `has_pending()` reports an active preview; `cancel_pending()` / `set_drawing_tool`
  discard it. `render_pending` previews Circle, Path/Brush polyline and Long/Short reward/risk
  boxes while placing.
- `DataAnchor { time, price }` is always in data space; drawings never store pixels. Moving and
  resizing go through the transform, so drawings survive pan, zoom, scale changes, window
  resizes and log scales. `translate_drawing` converts each anchor through the pixel delta so a
  vertical drag on a log scale scales prices correctly.
- `PlotTransform` is the geometry context: `plot`, `time`, `price`, `total_bars`,
  `reference_time`, `bar_step_ms`.
- Hit testing (`hit_test`): hidden or locked drawings return `None`; handles are checked first
  (radius `max(7 px, tolerance)`), then the body with `tolerance`. `hit_handle` returns the
  nearest handle within a radius. The chart checks the selected drawing's handles before
  front-to-back body testing so overlapping drawings remain editable.
- Editing helpers: `resize_drawing_handle(drawing, tf, handle, pixel, constrain_angle)`,
  `resize_drawing_handle_to_anchor(drawing, tf, handle, anchor, constrain_angle)` (exact snapped
  target used while snapping is active), `handle_positions` (pixel positions for
  `handle_anchor_indices`, so a Brush reports only its first/last handles), `constrain_angle(origin, target,
  45.0)`. Snapping uses the single shared `snap_pixel(series, tf, pixel, enabled) -> SnapResult`
  helper (nearest bar time + nearest OHLC when enabled; free conversion otherwise; `bar_index`
  always reported); `snap_anchor(series, tf, pixel, magnet)` is a thin wrapper returning only the
  anchor. Whole-drawing body drags use `drag_move_anchors(start_anchors, tf, series, press, last,
  grab, snap_enabled)`, which snaps the grabbed point to OHLC (same data-space delta for every
  anchor) or applies the free pixel translation from `press` to `last`.
- Selection rendering: the selected drawing's stroke (or rectangle/fib outline) uses
  `theme.selection`, and 8x8 handles (fill `theme.handle_fill`, border `theme.selection`) are
  drawn at `handle_anchor_indices` when it is visible and unlocked. Unselected locked drawings render with
  their own colour. A drawing that is locked while still selected keeps its selection colour
  but loses its handles; locking keeps the selection, and locked drawings cannot be hit-tested
  or modified. Hiding the selected drawing clears the selection. Hidden drawings are skipped
  entirely.
- `Chart` drawing API: `create_drawing(tool, anchors) -> Option<DrawingId>`,
  `add_drawing(Drawing) -> Option<DrawingId>` (validates, assigns a fresh id),
  `restore_drawings(Vec<Drawing>)`, `snapshot_drawings() -> Vec<Drawing>`, `delete_drawing(id)
  -> Option<Drawing>`, `duplicate_drawing(id) -> Option<DrawingId>` (fresh id, unlocked, anchors
  shifted one bar later, placed on top and selected), `set_drawing_locked`,
  `set_drawing_visible` (hiding the selected drawing clears the selection),
  `set_drawing_anchors`, `set_drawing_style`, `set_drawing_text`, `bring_to_front`,
  `send_to_back`, `raise_drawing`, `lower_drawing`, `nudge_drawing(id, dx, dy)` (keyboard
  arrows), `select_drawing(Option<DrawingId>)`, `drawing(id)`, `drawing_index(id)`,
  `selected_drawing()`. Z-order is vector order: later entries draw on top and win hit tests.
- **Scope:** drawings belong to the primary pane's main plot (pane index 0). Multi-pane
  layouts currently show the shared drawing set on pane 0 only; per-pane drawing sets are an
  app-level concern (separate `Chart` instances or future engine field).

### 8.1 Full tool catalogue and shared base (issue #125)

The P2-01..P2-19 catalogue extends `DrawingTool` with 102 variants while keeping the first
fourteen `ALL` rail entries and all thirteen legacy `DRAWING_TOOLS` storage ids unchanged.

- `ToolCategory` (19 categories in flyout order): `Cursors`, `Lines`, `Channels`, `Pitchforks`,
  `Fibonacci`, `Gann`, `ChartPatterns`, `ElliottWaves`, `Cycles`, `Forecasting`, `VolumeBased`,
  `Measurers`, `OptionsStrategies`, `Brushes`, `Arrows`, `Shapes`, `TextAndNotes`, `Content`,
  `Icons`. `ToolCategory::ALL` and `ToolCategory::tools()` drive flyout construction.
- `PlacementMode::{None, Eraser, OneClick, TwoClick, Sequential(usize), Path, Freehand}` and
  `ToolSpec` (`tool`, `category`, `name`, `storage_id`, `placement`, `anchor_count`,
  `max_anchors`, `shortcut`, `default_style: ToolStylePreset`) are the single shared base
  returned by `DrawingTool::spec()`. Creation, hit-testing, handles, move, resize, style, lock,
  hide, clone, delete and undo/redo in `Chart` read the spec; only geometry is tool-specific.
- `DrawingTool::CATALOGUE` lists the 93 persisted drawing tools (excluding Select, cursor modes
  and Eraser). `DrawingTool::ALL_TOOLS` lists all 102 variants with unique `storage_id()` and
  `from_storage_id()` mappings (including the legacy `fib_retracement` alias).
- `Drawing::params: DrawingParams` (`BTreeMap<String, String>`) carries forward-compatible
  geometry parameters such as Fibonacci `levels`, Gann `increment`/`divisions`/`squares`,
  `strike`/`premium` for options diagrams, `periods`/`cycles`, `rows`/`cols`/`turns` and icon
  `size`/glyph. `param`, `param_f64` and `param_usize` parse with finite, positive defaults.
- `ochart_engine::geometry` is the pure geometry generator: `generate_geometry(drawing, tf,
  series, palette) -> Vec<GeometryPrimitive>` maps `(tool, anchors, style, params, transform)` to
  `Line`, `Polyline`/polygon, `Rect` and `Text` primitives across five family modules
  (`trend`, `fib_gann`, `patterns`, `measurement`, `shapes`). `GeometryPrimitive::emit` converts
  them to `DisplayList` items and `hit_test_geometry` supplies shared body hit-testing for every
  catalogue tool. Series-derived drawing overlays (`regression trend`, `bars pattern`, `ghost
  feed`, `anchored VWAP`, volume profiles) generate deterministic visual geometry from their
  data-space anchor ranges over loaded bars: anchored VWAP, anchored volume profile and ghost
  feed accumulate or project forward from their start anchor, and Bars pattern copies a source
  bar range to a destination time. They never use data beyond loaded bars and never feed
  indicator or bar-close alert calculations; the no-lookahead invariant applies to indicator and
  bar-`t` computations, which remain unchanged.
- `MagnetMode::{Off, Weak, Strong}` applies to creation, whole-drawing moves, handle resizes,
  pending previews and snap re-evaluation via `snap_pixel_with_mode` and
  `drag_move_anchors_with_mode`; `Weak` snaps only within `WEAK_MAGNET_PIXELS` (8 px) of OHLC,
  `Strong` always snaps to the nearest OHLC, and Ctrl temporarily engages `Strong`.
- Anchors remain UTC ms + price (`DataAnchor`), so every catalogue drawing is timeframe- and
  symbol-independent and round-trips through `ochart-storage` with `Drawing.params`.

## 9. Replay (`ochart-replay`)

`ochart-replay` is independent of the engine and depends only on `ochart-core`.

- `ReplayView<'a>`: read-only window over closed bars exposing **only** `bars[..revealed]`.
  `len()`, `is_empty()`, `bars() -> &[ClosedBar]`, `iter()`, `get(index)` (None past the
  cursor), `first()`, `last()` (the cursor bar, treated as closed), `total()` (series length for
  progress display), `remaining()`, `at_end()`, `cursor_time()`; implements `IntoIterator` for
  both values and references. No method can reach a bar after the cursor, and forming bars are
  not represented at all, so studies/alerts written against the view cannot look ahead.
- `Speed`: `X1, X2, X5, X10, X50` (default `X1`) with `multiplier()` (1/2/5/10/50), `label()`
  (`"1x"`..`"50x"`), `Display`, `ALL`, `next()`/`previous()` (saturating).
- `ReplayCursor`: `revealed`, `total`, `playing`, `speed`, `buffering` (public fields, `Default`)
  plus `cursor_index()`, `at_end()`, `progress()` and `view(&bars)`.
- `ReplayScheduler`: pure state machine; every mutating call takes the caller's monotonic clock
  reading in milliseconds (`u64`) and no clock/thread/timer calls are made internally.
  - `new(total)` (1 bar per second at 1x, all bars available), `with_timing(total,
    base_interval_ms)` (intervals below 1 ms clamp to 1 ms), `with_availability(total,
    available, base_interval_ms)`.
  - `play(now)` anchors a timing segment at the current cursor. Calling `play` while already
    playing is a true no-op: it returns immediately without touching `playing`, `buffering`, the
    cursor or the anchor (so a later `advance` still counts bars from the original anchor).
    Calling `play` at the end is a no-op and leaves the scheduler paused. If the cursor has
    caught up with `available < total`, playback starts in `buffering` state.
  - `advance(now) -> usize` computes
    `target = anchor_revealed + floor((now - anchor_ms) * speed / base_interval_ms)` capped at
    `min(available, total)` and returns the number of newly revealed bars. The anchor is kept
    while the target is below the cap, so timing is independent of how often the app ticks:
    stall/sleep catch-up reveals exactly the due bars once, repeated calls for the same instant
    are idempotent, and a backwards clock reading is ignored. When capped by `available` the
    scheduler sets `buffering = true` (keeping `playing = true`) and re-anchors at `now` so
    later-arriving data resumes at the normal rate instead of bursting; when the cursor reaches
    `total` it clears `playing` and `buffering` (auto-pause at end).
  - `pause()` stops immediately (subsequent `advance` calls return 0). `toggle(now)` switches.
    `set_speed(speed, now)` first reveals anything due under the old speed up to `now`, then
    anchors the new speed at `now`.
  - `step(now)` reveals at most one bar regardless of play state (returns `bool`) and
    re-anchors the timer at `now`. `seek(revealed, now)` jumps (clamped to available/total): while
    playing, reaching or passing the loaded edge (`revealed >= available < total`) sets
    `buffering` immediately, before the next timing interval elapses, and seeking back below
    `available` clears it; while paused, `buffering` stays false until `play` is called.
    `reset()` returns to zero revealed and paused. `set_available(available, now)` updates the
    loaded count. `set_total(total, now)` updates the series length: if the series was fully
    loaded before the update (`available == total`), `available` mirrors the new `total`
    (appended bars are treated as loaded); if only part was available, `available` is kept and
    clamped to the new `total`. Both re-anchor at `now`.
  - Accessors: `revealed()`, `total()`, `available()`, `playing()`, `buffering()`, `speed()`,
    `base_interval_ms()`, `cursor()`, `view(&bars)`.

### App integration sketch

```rust
use ochart_replay::{ReplayScheduler, Speed};

// Starting replay at bar 500 of a loaded series:
let mut scheduler = ReplayScheduler::with_timing(series_len, 1_000);
scheduler.set_available(loaded_len, now_ms);
scheduler.seek(500, now_ms);
scheduler.set_speed(Speed::X5, now_ms);
scheduler.play(now_ms);

// On a timer tick (the timer only wakes the app; it never drives the count):
let revealed_before = scheduler.revealed();
let delta = scheduler.advance(now_ms);
if delta > 0 {
    // Rebuild the chart with bars[..scheduler.revealed()] (cursor bar is closed).
    let view = scheduler.view(&all_closed_bars);
    chart.panes[0].series.bars = view.bars().to_vec();
    chart.panes[0].series.forming = None; // forming/live updates stay buffered elsewhere
    chart.refresh_scales();
}
let cursor = scheduler.cursor(); // { revealed, total, playing, speed, buffering }
```

Studies and alerts should be computed from `view.bars()` and rebuilt/cached by revealed count;
forming or live feed updates never enter the replay view. The scheduler reports `buffering` when
the cursor catches up with not-yet-loaded history so the app can show a buffering indicator and
call `set_available` as pages arrive.

### History-start marker

`Chart::history_start: Option<HistoryStart>` (also `with_history_start` / `set_history_start`) lets
the app mark where loaded history begins. `HistoryStart` carries the UTC epoch-millisecond `time`,
a short `label` (for example "History begins") and an optional `detail` line. When set and the
marker time maps inside the primary pane's plot, `build_display_list` draws a dashed vertical line
across that pane in `theme.alert` with a rounded tag near the top of the plot containing the label
and optional detail (flipped to the left of the line when it would overflow the right edge). The
app sets it each frame for tick panes from the first loaded trade/oldest tick bar. See
`Chart::history_start` and `render_history_start` in `ochart-engine`.

## 10. Golden snapshots

Fourteen CPU snapshots live under `crates/ochart-engine/tests/goldens/*.png` (600x380, RGBA). They are
rendered through `ochart_render::Renderer` and the CPU reference rasterizer using a deterministic
test-only bitmap `TextRasterizer` (3x5 glyphs at 2x scale, so glyph shapes differ from DirectWrite
in production). Each image is compared pixel-for-pixel with the committed PNG (stored-deflate
PNG encoder from `ochart-render`, so each file is ~912 KB).

| File | What it shows |
|---|---|
| `candles_dark.png` | 80 one-minute candles, volume histogram, SMA 5 overlay, last-price line + tag, dark theme, UTC axis. |
| `candles_light.png` | Same data in the light theme with `America/New_York` display timezone: axis labels shift to 09:45–10:45 local (view-only). |
| `high_contrast_dark.png` | High-contrast dark palette: 2 px candle strokes, no vertical grid lines, bright direction colours and labels. |
| `series_types.png` | Three stacked panes (equal weights, two splitters): OHLC + volume, Line (series[1]), Area (series[2]) with the shared time axis on the bottom pane. |
| `studies_overlay_own_pane.png` | Candles + SMA overlay + two own-pane groups (RSI with two line plots, MACD histogram), showing sub-plot titles, own scales and tick labels. |
| `drawings_all_tools.png` | All eight drawing tools in one view: trendline, ray, horizontal line, vertical line, rectangle, selected Fibonacci (handles + seven labelled levels), text label and measure box with statistics label. |
| `drawing_edit_state.png` | Zoomed-in edit state (12 px bars): selected trendline with handles, measure box with stats, text label and a pending Fibonacci creation preview. |
| `drawings_full_tool_set.png` | Circle (dotted blue with fill), Path (dashed green, opacity 200), selected Brush (orange with first/last handles), dashed translucent trendline, and Long/Short position boxes with reward/risk zones, labels and stats boxes. |
| `crosshair.png` | Magnet crosshair snapped to bar 42: 4-3 dashed lines on the bar-slot centre, price tag `107.420` and time tag `2026-03-02 15:12` (unchanged by the #67 slot-snapping work: bar 42 is an existing slot already drawn at its centre). |
| `own_pane_oscillators.png` | Light theme Line series with a Dots overlay plus RSI and MACD own-pane groups; exercises `Dots`, `Histogram` and line plots. |
| `empty_chart.png` | Empty candle series: background, axis columns, rules and active-pane outline only, proving empty-state safety. |
| `custom_style_watermark_countdown.png` | Custom candle body/border/wick colours, 32-band gradient background, custom grid/axis/price-line colours, translucent "OCHART DEMO" watermark, yellow last-price tag with countdown `01:15` beneath it and an SMA overlay. |
| `minimal_chart_hidden_scales.png` | Hidden price/time axes, grid off, price line off (no tag or countdown), crosshair off despite an active hover, watermark "OCHART" behind an SMA overlay on the expanded plot. |
| `tick_history_start.png` | Irregular-time tick candles (`irregular_time = true`, uneven millisecond gaps), orange dashed **History begins** boundary at the first slot and two-line tag `History begins` / `Tick history starts 2026-01-01 00:00 UTC` (issue #72). |

Additional tests (`themes_are_distinct_and_rendering_is_deterministic`,
`zoom_levels_and_dpi_scaled_areas_render`) verify all four themes produce distinct deterministic
frames, the background fill is the first display item, and zoom levels (1 px, 24 px bars) and a
2x-DPI 1200x760 canvas render safely. `tests/chart_experience.rs` (12 tests) covers the countdown
placement/edge flip/tick-label avoidance/short panes, `format_countdown` formatting and the
`countdown`/`watermark` module unit tests, split candle fills and strokes, candle part
visibility (every body/border/wick up/down flag alone and combined, outline-only and
borderless-fill rects, untranslated defaults and doji combined-switch rules), gradient bands
tiling and colour interpolation, watermark sanitization/centering/z-order,
grid/crosshair/price-line/axis-colour switches, price-line contrast labels, and hidden-scale
layout with transforms and drawings. The 13 engine golden PNGs that predate #72 (including #68's `drawings_full_tool_set.png`) are unchanged by #72; #72 added `tick_history_start.png` (14 total).

Regenerate after an intentional visual change (then inspect every PNG before committing):

```powershell
$env:UPDATE_GOLDENS = "1"; cargo test -p ochart-engine --test goldens
Remove-Item Env:UPDATE_GOLDENS
cargo test -p ochart-engine --test goldens
```

## 11. Benchmarks

The engine test suite includes ignored release benchmarks in `crates/ochart-engine/tests/perf.rs`:

```powershell
cargo test -p ochart-engine --release --test perf -- --ignored --nocapture
```

Recorded 2026-12-26 on the development machine (AMD Ryzen 5 2600, 6 cores / 12 threads, Windows 10
Pro 19045, rustc 1.100.1, release profile, 1920x1080, debug-free deterministic dataset, 100,000
one-minute candles + 3 overlay line studies, 8% auto padding):

| Workload | Display items | p50 | p95 | p99 | max |
|---|---:|---:|---:|---:|---:|
| `build_display_list` 100k bars, single pane, 3 overlays (40 runs) | 1,012 | 0.212 ms | 0.401 ms | 0.492 ms | 0.492 ms |
| `build_display_list` 4 panes x 10k bars, 1 overlay each (40 runs) | 2,582 | 0.296 ms | 0.381 ms | 0.646 ms | 0.646 ms |
| `build_display_list` 100k bars at maximum zoom-out (0.5 px bars, 20 runs) | 11,433 | 2.008 ms | 2.972 ms | 4.507 ms | 4.507 ms |
| `Renderer::build_frame` on the 1,012-item list, CPU-only, mock text rasterizer (12 runs) | 35 batches | 1.218 ms | 1.652 ms | 2.335 ms | 2.335 ms |
| CPU reference `rasterize` of that frame at 1920x1080 (8 runs) | — | 793.072 ms | 841.414 ms | 841.414 ms | 841.414 ms |

The reference rasterizer is a correctness oracle, not a performance path; the GPU backend is
measured in the app/renderer workstream. Display-list build stays well inside the 16.7 ms frame
budget for 100k bars because items are emitted only for the visible index range (about 230 bars at
8 px/bar on a 1920 px canvas) plus overlays and axes.

## 12. Test inventory and known gaps

Unit tests (all in-crate, deterministic, no network or OS services):

- `ochart-core`: 32 unit tests - 13 pre-existing bar/series/timeframe tests, 13 civil-time
  tests (calendar round-trips across eras, leap years, weekdays, negative epoch milliseconds,
  pattern tokens, exact New York/London/Berlin/Sydney DST transitions, Asian offsets, all bundled
  zones parse, malformed TZif errors, a synthetic 32-bit TZif v1 fixture, far-future POSIX footer
  rules at year 2400, extreme instants) and 6 format tests; 2 doctests.
- `ochart-replay`: 19 tests including 10,000-bar determinism across all five speeds, two tick
  granularities and repeated runs (each bar revealed exactly once, identical checkpoints), stalls,
  pause/resume, auto-pause, buffering/availability/extension, seek/step clamping, speed change,
  no-lookahead canary, empty/degenerate inputs, `play` called while already playing/at end/while
  buffering, seeking to the loaded edge while playing, and `set_total` growing `available` when
  the series was fully loaded; 1 doctest.
- `ochart-engine`: 75 unit tests across themes, model, scales, ticks (including D1 UTC bars in
  New York, hourly bars in Tokyo/Kolkata and session-gapped intraday data), drawing
  geometry/hit testing for all thirteen tools, Fibonacci levels, position levels, measure statistics, shared
  snapping/magnet snapping and Ctrl-held snap modifier re-evaluation (creation, previews, handle
  resize, body drags), angle constraints, layout/splitter math, own-pane collapse when hidden,
  shared time axis with an empty bottom pane, interaction, crosshair slot snapping (existing
  slots, extrapolated empty slots, left clamp, Ctrl price snap/release, axis tags, legend
  fallback and leave), drawing management and empty/degenerate safety; 13 golden tests and the
  `tests/drawing_tools.rs` suite (6 tests covering new tool metadata, Circle/Path/Brush position
  geometry, Path finish via Enter/double-click/first-last/Esc and max anchors, Brush sampling,
  line styles/opacity/labels rendering and brush handle limits); 2 performance guard tests
  (ignored release benchmarks), 3 doctests.

Documented limitations and deviations:

- **No serde in engine types** (dependency policy): `Drawing`, `DataAnchor`, `DrawingStyle` and
  settings are plain public Rust types; the app/storage map them to versioned DTOs.
- **Drawings render only in pane 0.** Multi-pane charts share one drawing list in the primary
  pane; per-pane drawing sets are not modelled.
- **No text measurement.** Axis width is fixed at 68 px (rather than growing to the widest
  label), time labels near plot edges keep only their tick mark, and label/tag widths use the
  0.72 em estimate. The real DirectWrite font may leave slightly different spacing inside tags.
- **No damage regions / static history layers.** The display list is rebuilt per call and carries
  no dirty-rectangle hints; the app/renderer decide repaint granularity. This is deferred beyond
  this workstream.
- **Price axis pointer drag** is exposed as `PriceScale::pan_pixels`/`zoom_at` but the chart does
  not start a price-scale drag on axis-column pointer input (ctrl+wheel zoom is wired).
  Crosshair is only active over the main plot, not over axis columns or own-pane sub-plots.
- **Per-pane time scales** are supported with `sync_time = false`, but there is no UI for it in
  the engine; top-level own-pane groups always share their pane's time scale.
- **Log scales with non-positive data** clamp the low bound (`high * 1e-3`) or fall back to
  `0.01..=1.0` when no positive high exists; non-positive prices map to the plot bottom.
- **Tick density heuristics** (28 px per price label, 48 px minimum time-label spacing, 24 px
  edge margin) are fixed and documented above rather than measured from real glyphs.
- **Time ticks sit on bar slots, not between them.** A tick is placed on the first bar whose
  local time enters a new granularity bucket; with bars coarser than the local boundary the tick
  can sit up to one bar away from the exact boundary instant, and gaps spanning several buckets
  produce a single tick at the first bar after the gap.
- **Golden PNG size:** `ochart-render`'s encoder uses stored (uncompressed) deflate, so each
  600x380 golden is ~912 KB. Golden text uses the test bitmap rasterizer, not DirectWrite.
- **Benchmarks** cover display-list emission and CPU interpreter/rasterization only; GC-free GPU
  presentation, device loss, multi-threaded UI integration and memory ceilings are verified in
  the renderer/app workstreams. The 100k fixture is generated in-process rather than loaded from
  disk fixtures.
- **Replay clock:** `ReplayScheduler` expects a monotonic millisecond clock supplied by the app;
  backward readings are ignored rather than panicking. `ReplayView::total()` exposes the full
  series length for progress display only.
- Bundled timezones are a 10-zone subset of tzdata 2026f; running the full IANA database is not
  included. Zones outside the subset fall back to UTC in the chart.
