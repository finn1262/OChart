//! Price and time scales: data-space to pixel-space transforms, zoom and pan math.

use ochart_core::format::{decimals_for_range, format_price};

use crate::model::SeriesData;

/// Display mode of a price axis.
///
/// [`PriceScaleMode::Logarithmic`] changes the mapping as well as the labels; `Percent` and
/// `IndexedTo100` change axis labels relative to a reference price while keeping the underlying
/// price mapping and drawing anchors untouched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PriceScaleMode {
    /// Regular price labels and linear (or log when `log` is set) mapping.
    #[default]
    Regular,
    /// Percentage labels relative to a reference price.
    Percent,
    /// Labels indexed to 100 relative to a reference price.
    IndexedTo100,
    /// Logarithmic price mapping and decade labels.
    Logarithmic,
}
/// Vertical price scale of a pane (linear or logarithmic), with auto-fit or manual bounds.
///
/// `min` and `max` hold the price range mapped to the bottom and top of the plot area. When
/// `auto` is true the chart engine recomputes them from the visible bars (with `padding` of the
/// data range added on each side) on every layout/build; panning or zooming the price axis
/// switches to manual mode. Non-finite values and degenerate ranges never panic: mappings fall
/// back to finite positions.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceScale {
    /// When true, the chart auto-fits `min`/`max` to visible data (overriding stored bounds).
    pub auto: bool,
    /// Bottom price of the mapped range.
    pub min: f64,
    /// Top price of the mapped range.
    pub max: f64,
    /// Logarithmic price axis when true (non-positive prices clamp to the plot bottom).
    /// Kept in sync with [`PriceScale::mode`] for compatibility.
    pub log: bool,
    /// Inverted price axis: low prices at the top, high prices at the bottom.
    pub invert: bool,
    /// Display mode of the price axis (label formatting and logarithmic mapping).
    pub mode: PriceScaleMode,
    /// Fraction of the visible data range added above and below when auto-fitting (0..=0.5).
    pub padding: f32,
}

impl Default for PriceScale {
    fn default() -> Self {
        Self::new()
    }
}

impl PriceScale {
    /// Default auto-fit padding (8% of the visible range on each side).
    pub const DEFAULT_PADDING: f32 = 0.08;

    /// Creates an auto-fitting linear scale over the placeholder range `0.0..=1.0`.
    pub const fn new() -> Self {
        Self {
            auto: true,
            min: 0.0,
            max: 1.0,
            log: false,
            invert: false,
            mode: PriceScaleMode::Regular,
            padding: Self::DEFAULT_PADDING,
        }
    }

    /// Creates a manual linear scale over `min..=max`, or `None` unless both are finite and
    /// `max > min`.
    pub fn manual(min: f64, max: f64) -> Option<Self> {
        if min.is_finite() && max.is_finite() && max > min {
            Some(Self {
                auto: false,
                min,
                max,
                log: false,
                invert: false,
                mode: PriceScaleMode::Regular,
                padding: Self::DEFAULT_PADDING,
            })
        } else {
            None
        }
    }

    /// Fits `min`/`max` to a data range plus padding (used for auto scales).
    ///
    /// Non-finite bounds reset the scale to `0.0..=1.0`. Equal bounds are widened around the
    /// value so the range stays non-degenerate. With `log = true`, a range whose low is
    /// non-positive is clamped to `high * 1e-3`; a range with `high <= 0` falls back to
    /// `0.01..=1.0`. Padding is applied in log space for logarithmic scales.
    pub fn auto_fit(&mut self, low: f64, high: f64) {
        let bounds = match (low.is_finite(), high.is_finite()) {
            (true, true) => Some((low.min(high), low.max(high))),
            (true, false) => Some((low, low)),
            (false, true) => Some((high, high)),
            (false, false) => None,
        };
        let Some((mut lo, mut hi)) = bounds else {
            self.min = 0.0;
            self.max = 1.0;
            return;
        };
        if self.log {
            if hi <= 0.0 {
                self.min = 0.01;
                self.max = 1.0;
                return;
            }
            if lo <= 0.0 {
                lo = hi * 1e-3;
            }
        }
        if hi - lo <= 0.0 {
            if self.log {
                let delta = (hi.abs() * 0.01).max(1e-6);
                lo = (hi - delta).max(hi * 0.5);
                hi += delta;
            } else {
                let half = (lo.abs() * 0.005).max(0.000_1);
                lo -= half;
                hi += half;
            }
        }
        let pad = if self.padding.is_finite() {
            f64::from(self.padding.clamp(0.0, 0.5))
        } else {
            f64::from(Self::DEFAULT_PADDING)
        };
        if self.log {
            let log_lo = lo.ln();
            let log_hi = hi.ln();
            let span = log_hi - log_lo;
            if span.is_finite() && span > 0.0 {
                lo = (log_lo - span * pad).exp();
                hi = (log_hi + span * pad).exp();
            }
        } else {
            let span = hi - lo;
            lo -= span * pad;
            hi += span * pad;
        }
        if lo.is_finite() && hi.is_finite() && hi > lo {
            self.min = lo;
            self.max = hi;
        } else {
            self.min = 0.0;
            self.max = 1.0;
        }
    }

    /// Switches to manual mode with explicit bounds.
    ///
    /// Returns `false` (leaving the scale untouched) unless both bounds are finite and
    /// `max > min`.
    pub fn set_manual(&mut self, min: f64, max: f64) -> bool {
        if !min.is_finite() || !max.is_finite() || max <= min {
            return false;
        }
        self.min = min;
        self.max = max;
        self.auto = false;
        true
    }

    /// Re-enables auto-fitting; the next layout/build recomputes the bounds from visible data.
    pub fn enable_auto(&mut self) {
        self.auto = true;
    }

    /// Enables or disables the logarithmic mapping. Existing non-positive bounds stay safe: the
    /// logarithmic mapping is only applied while both effective bounds are positive.
    pub fn set_log(&mut self, log: bool) {
        self.log = log;
        if log {
            self.mode = PriceScaleMode::Logarithmic;
        } else if self.mode == PriceScaleMode::Logarithmic {
            self.mode = PriceScaleMode::Regular;
        }
    }

    /// Enables or disables the inverted (low-at-top) price mapping.
    pub fn set_invert(&mut self, invert: bool) {
        self.invert = invert;
    }

    /// Returns the scale with the inverted price mapping (builder style).
    pub const fn with_invert(mut self, invert: bool) -> Self {
        self.invert = invert;
        self
    }

    /// Sets the price-axis display mode, keeping `log` in sync for the logarithmic mapping.
    pub fn set_mode(&mut self, mode: PriceScaleMode) {
        self.mode = mode;
        self.log = mode == PriceScaleMode::Logarithmic;
    }

    /// Returns the scale with a display mode (builder style).
    pub fn with_mode(mut self, mode: PriceScaleMode) -> Self {
        self.set_mode(mode);
        self
    }

    /// Formats a price or tick value for this axis mode.
    ///
    /// `reference` (typically the pane's last close) anchors `Percent` and `IndexedTo100` labels;
    /// without a finite positive reference the mode falls back to regular price labels.
    pub fn display_label(&self, price: f64, decimals: u32, reference: Option<f64>) -> String {
        let regular = || format_price(price, decimals);
        if !price.is_finite() {
            return regular();
        }
        match self.mode {
            PriceScaleMode::Regular | PriceScaleMode::Logarithmic => regular(),
            PriceScaleMode::Percent | PriceScaleMode::IndexedTo100 => {
                let Some(reference) = reference.filter(|value| value.is_finite() && *value > 0.0)
                else {
                    return regular();
                };
                if self.mode == PriceScaleMode::Percent {
                    format!("{:+.2}%", (price / reference - 1.0) * 100.0)
                } else {
                    format!("{:.2}", price / reference * 100.0)
                }
            }
        }
    }
    /// Effective finite bounds with `max > min`.
    ///
    /// Each bound is clamped to `-1e300..=1e300` so widening arithmetic cannot overflow to
    /// infinity; a non-finite bound falls back to a unit-wide range around the finite one, and
    /// degenerate bounds (including `f64::MAX` or repeated values) are widened around their
    /// centre. Both returned values are always finite with `max > min`.
    pub fn sanitized(&self) -> (f64, f64) {
        const LIMIT: f64 = 1.0e300;
        let clamp = |value: f64| value.clamp(-LIMIT, LIMIT);
        let (mut lo, mut hi) = match (self.min.is_finite(), self.max.is_finite()) {
            (true, true) => (clamp(self.min), clamp(self.max)),
            (true, false) => {
                let low = clamp(self.min);
                if low < LIMIT {
                    (low, low + 1.0)
                } else {
                    (low, low)
                }
            }
            (false, true) => {
                let high = clamp(self.max);
                if high > -LIMIT {
                    (high - 1.0, high)
                } else {
                    (high, high)
                }
            }
            (false, false) => (0.0, 1.0),
        };
        if hi <= lo {
            let center = lo;
            let half = if self.log && center > 0.0 {
                center * 0.1
            } else {
                (center.abs().max(1.0) * 0.5).min(LIMIT)
            };
            lo = center - half;
            hi = center + half;
            if self.log && lo <= 0.0 {
                lo = hi * 0.5;
            }
        }
        if lo.is_finite() && hi.is_finite() && hi > lo {
            (lo, hi)
        } else {
            (0.0, 1.0)
        }
    }

    /// True when the logarithmic mapping is actually in effect (flag set and bounds positive).
    pub fn effective_log(&self) -> bool {
        if !self.log {
            return false;
        }
        let (lo, hi) = self.sanitized();
        lo > 0.0 && hi > 0.0
    }

    /// Maps a price to a vertical pixel coordinate inside the plot `[top, top + height]`.
    ///
    /// Higher prices map to smaller `y`. Non-finite prices map to the vertical midpoint;
    /// non-positive prices on a log scale map to the bottom edge. With `height <= 0` or
    /// non-finite inputs the result is `top` (finite). Prices outside `min..=max` extrapolate
    /// linearly beyond the plot so drawings can extend past the data range.
    pub fn price_to_y(&self, price: f64, top: f32, height: f32) -> f32 {
        let safe_top = if top.is_finite() { top } else { 0.0 };
        if !height.is_finite() || height <= 0.0 {
            return safe_top;
        }
        let (lo, hi) = self.sanitized();
        let midpoint = safe_top + height * 0.5;
        if !price.is_finite() {
            return midpoint;
        }
        let mut fraction = if self.effective_log() {
            if price <= 0.0 {
                0.0
            } else {
                (price.ln() - lo.ln()) / (hi.ln() - lo.ln())
            }
        } else {
            (price - lo) / (hi - lo)
        };
        if self.invert {
            fraction = 1.0 - fraction;
        }
        let y = safe_top + height * (1.0 - fraction as f32);
        if y.is_finite() { y } else { midpoint }
    }

    /// Inverse of [`PriceScale::price_to_y`]: maps a pixel `y` to a price.
    ///
    /// Non-finite inputs or a degenerate plot height return the midpoint price (finite).
    pub fn y_to_price(&self, y: f32, top: f32, height: f32) -> f64 {
        let (lo, hi) = self.sanitized();
        let log = self.effective_log();
        let midpoint = if log {
            ((lo.ln() + hi.ln()) * 0.5).exp()
        } else {
            lo + (hi - lo) * 0.5
        };
        if !y.is_finite() || !top.is_finite() || !height.is_finite() || height <= 0.0 {
            return if midpoint.is_finite() { midpoint } else { lo };
        }
        let fraction = if self.invert {
            (y - top) / height
        } else {
            1.0 - (y - top) / height
        };
        let price = if log {
            (lo.ln() + (hi.ln() - lo.ln()) * f64::from(fraction)).exp()
        } else {
            lo + (hi - lo) * f64::from(fraction)
        };
        if price.is_finite() { price } else { midpoint }
    }

    /// Zooms the price axis around the pixel `anchor_y` and switches to manual mode.
    ///
    /// `factor > 1` zooms in (narrows the visible price range), `factor < 1` zooms out.
    /// Returns `false` for non-finite or non-positive factors, a degenerate height, or when the
    /// result would not be a valid finite range.
    pub fn zoom_at(&mut self, anchor_y: f32, factor: f32, top: f32, height: f32) -> bool {
        if !factor.is_finite() || factor <= 0.0 || !height.is_finite() || height <= 0.0 {
            return false;
        }
        let (lo, hi) = self.sanitized();
        let log = self.effective_log();
        let anchor = self.y_to_price(anchor_y, top, height);
        if !anchor.is_finite() {
            return false;
        }
        let shrink = 1.0 / f64::from(factor);
        let (new_lo, new_hi) = if log && anchor > 0.0 {
            let log_anchor = anchor.ln();
            (
                (log_anchor + (lo.ln() - log_anchor) * shrink).exp(),
                (log_anchor + (hi.ln() - log_anchor) * shrink).exp(),
            )
        } else {
            (
                anchor + (lo - anchor) * shrink,
                anchor + (hi - anchor) * shrink,
            )
        };
        if !new_lo.is_finite() || !new_hi.is_finite() || new_hi <= new_lo {
            return false;
        }
        self.min = new_lo;
        self.max = new_hi;
        self.auto = false;
        true
    }

    /// Pans the price axis by dragging the chart content `delta_y` pixels (positive = down) and
    /// switches to manual mode. Returns `false` when the delta is zero/non-finite or the plot is
    /// degenerate.
    pub fn pan_pixels(&mut self, delta_y: f32, top: f32, height: f32) -> bool {
        if !delta_y.is_finite() || delta_y == 0.0 || !height.is_finite() || height <= 0.0 {
            return false;
        }
        let price_at_top = self.y_to_price(top - delta_y, top, height);
        let price_at_bottom = self.y_to_price(top + height - delta_y, top, height);
        // An inverted axis maps low prices to the top, so the top/bottom samples swap roles.
        let (new_min, new_max) = if self.invert {
            (price_at_top, price_at_bottom)
        } else {
            (price_at_bottom, price_at_top)
        };
        if !new_min.is_finite() || !new_max.is_finite() || new_max <= new_min {
            return false;
        }
        self.min = new_min;
        self.max = new_max;
        self.auto = false;
        true
    }

    /// Suggested label decimals for the current scale range.
    pub fn decimals_hint(&self) -> u32 {
        let (lo, hi) = self.sanitized();
        decimals_for_range(lo, hi)
    }
}

/// Horizontal time scale: maps fractional bar indices to pixel coordinates.
///
/// Bar `index` is drawn in a slot of width `bar_width` pixels whose centre is
/// `index_to_x(index)`. The slot of the newest bar (`total_bars - 1`) ends
/// `right_offset * bar_width` pixels left of the plot's right edge. Negative indices and indices
/// past the last bar extrapolate linearly, which is what data-space drawings rely on beyond the
/// data range. `right_offset` is measured in bar slots (fractional).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeScale {
    /// Width of one bar slot in physical pixels, clamped to `0.5..=80.0` when used.
    pub bar_width: f32,
    /// Empty space between the newest bar slot and the plot's right edge, in bar slots.
    pub right_offset: f32,
}

impl Default for TimeScale {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeScale {
    /// Minimum zoom-in bar width in pixels.
    pub const MIN_BAR_WIDTH: f32 = 0.5;
    /// Maximum zoom-out bar width in pixels.
    pub const MAX_BAR_WIDTH: f32 = 80.0;
    /// Default bar width in pixels.
    pub const DEFAULT_BAR_WIDTH: f32 = 8.0;
    /// Default right margin in bar slots.
    pub const DEFAULT_RIGHT_OFFSET: f32 = 6.0;

    /// Creates a time scale with the default bar width and right margin.
    pub const fn new() -> Self {
        Self {
            bar_width: Self::DEFAULT_BAR_WIDTH,
            right_offset: Self::DEFAULT_RIGHT_OFFSET,
        }
    }

    /// Creates a time scale with a specific bar width (clamped to the valid range) and the
    /// default right margin.
    pub fn with_bar_width(bar_width: f32) -> Self {
        let width = if bar_width.is_finite() {
            bar_width.clamp(Self::MIN_BAR_WIDTH, Self::MAX_BAR_WIDTH)
        } else {
            Self::DEFAULT_BAR_WIDTH
        };
        Self {
            bar_width: width,
            right_offset: Self::DEFAULT_RIGHT_OFFSET,
        }
    }

    /// Sanitized bar width (finite, within `0.5..=80.0`).
    pub fn safe_bar_width(&self) -> f32 {
        if self.bar_width.is_finite() {
            self.bar_width
                .clamp(Self::MIN_BAR_WIDTH, Self::MAX_BAR_WIDTH)
        } else {
            Self::DEFAULT_BAR_WIDTH
        }
    }

    /// Sanitized right margin (finite, in bar slots).
    pub fn safe_right_offset(&self) -> f32 {
        if self.right_offset.is_finite() {
            self.right_offset
        } else {
            Self::DEFAULT_RIGHT_OFFSET
        }
    }

    /// Number of bar slots that fit in `plot_width` pixels.
    pub fn visible_bars(&self, plot_width: f32) -> f32 {
        if plot_width.is_finite() && plot_width > 0.0 {
            plot_width / self.safe_bar_width()
        } else {
            0.0
        }
    }

    /// Pixel x of the centre of bar slot `index` (fractional indices extrapolate).
    ///
    /// With `total_bars == 0` the reference "last" index is `-1` so index 0 still maps to a
    /// meaningful slot left of the right margin; `x_to_index` is always its inverse.
    pub fn index_to_x(
        &self,
        index: f32,
        plot_left: f32,
        plot_width: f32,
        total_bars: usize,
    ) -> f32 {
        if !plot_left.is_finite() || !plot_width.is_finite() || !index.is_finite() {
            return if plot_left.is_finite() {
                plot_left
            } else {
                0.0
            };
        }
        let width = self.safe_bar_width();
        let right = plot_left + plot_width;
        let last = total_bars as f32 - 1.0;
        right - (self.safe_right_offset() + (last - index) + 0.5) * width
    }

    /// Fractional bar index at pixel `x` (inverse of [`TimeScale::index_to_x`]).
    pub fn x_to_index(&self, x: f32, plot_left: f32, plot_width: f32, total_bars: usize) -> f32 {
        if !x.is_finite() || !plot_left.is_finite() || !plot_width.is_finite() {
            return 0.0;
        }
        let width = self.safe_bar_width();
        let right = plot_left + plot_width;
        let last = total_bars as f32 - 1.0;
        last - ((right - x) / width - self.safe_right_offset() - 0.5)
    }

    /// Left pixel edge of the slot of bar `index`.
    pub fn bar_left(
        &self,
        index: usize,
        plot_left: f32,
        plot_width: f32,
        total_bars: usize,
    ) -> f32 {
        self.index_to_x(index as f32, plot_left, plot_width, total_bars)
            - self.safe_bar_width() * 0.5
    }

    /// Fractional index range visible in a plot of `plot_width` pixels, as
    /// `(leftmost_index, rightmost_index)` in ascending order.
    pub fn visible_index_range(&self, plot_width: f32, total_bars: usize) -> (f32, f32) {
        let width = self.safe_bar_width();
        let last = total_bars as f32 - 1.0;
        let rightmost = last + self.safe_right_offset() + 0.5;
        let leftmost = rightmost - self.visible_bars(plot_width);
        let _ = width;
        (leftmost.min(rightmost), leftmost.max(rightmost))
    }

    /// Integer bar index range intersecting the plot (indices whose slot touches the plot),
    /// clamped to `0..=total_bars - 1`. Returns `None` when no bar is visible or the plot or
    /// series is empty.
    pub fn data_range(&self, plot_width: f32, total_bars: usize) -> Option<(usize, usize)> {
        if total_bars == 0 || !plot_width.is_finite() || plot_width <= 0.0 {
            return None;
        }
        let (lo, hi) = self.visible_index_range(plot_width, total_bars);
        let last_index = total_bars - 1;
        if hi < 0.0 || lo > last_index as f32 {
            return None;
        }
        let first = lo.floor().max(0.0) as usize;
        let last = (hi.ceil().max(0.0) as usize).min(last_index);
        if first > last {
            None
        } else {
            Some((first, last))
        }
    }

    /// Sane bounds for `right_offset` at a given plot width and series length.
    ///
    /// Lower bound: panning right (older bars) stops with the oldest bar at the left edge when
    /// the series fills or overflows the plot; when every bar fits with room to spare the oldest
    /// bar can be dragged as far as the right edge. Upper bound: the newest bar can be pushed to
    /// the left edge of the plot.
    fn offset_bounds(&self, plot_width: f32, total_bars: usize) -> (f32, f32) {
        let visible = self.visible_bars(plot_width);
        let lo = if total_bars as f32 >= visible {
            visible - total_bars as f32
        } else {
            -(total_bars.saturating_sub(1) as f32)
        };
        let hi = (visible - 1.0).max(lo);
        (lo, hi)
    }

    /// Clamps `right_offset` to sane bounds and returns the clamped value.
    ///
    /// The oldest bar can be brought to the left edge (long series) or right edge (short
    /// series), and the newest bar can be pushed to the left edge of the plot
    /// (`right_offset = visible - 1`).
    pub fn clamp_right_offset(&self, plot_width: f32, total_bars: usize) -> f32 {
        let (lo, hi) = self.offset_bounds(plot_width, total_bars);
        self.safe_right_offset().clamp(lo, hi)
    }

    /// Sets `right_offset` clamped to sane bounds, returning `true` when it changed.
    pub fn set_right_offset(
        &mut self,
        right_offset: f32,
        plot_width: f32,
        total_bars: usize,
    ) -> bool {
        if !right_offset.is_finite() {
            return false;
        }
        let (lo, hi) = self.offset_bounds(plot_width, total_bars);
        let clamped = right_offset.clamp(lo, hi);
        let changed = (clamped - self.safe_right_offset()).abs() > 1e-6;
        self.right_offset = clamped;
        changed
    }

    /// Zooms around the pixel `anchor_x` so the bar under the cursor stays under it.
    ///
    /// `factor > 1` zooms in (wider bars), `factor < 1` zooms out. Returns `true` when the bar
    /// width changed. The right offset is clamped afterwards, so the anchor can drift slightly
    /// at the clamping bounds.
    pub fn zoom_at(
        &mut self,
        anchor_x: f32,
        factor: f32,
        plot_left: f32,
        plot_width: f32,
        total_bars: usize,
    ) -> bool {
        if !factor.is_finite()
            || factor <= 0.0
            || !anchor_x.is_finite()
            || !plot_width.is_finite()
            || plot_width <= 0.0
        {
            return false;
        }
        let old_width = self.safe_bar_width();
        let new_width = (old_width * factor).clamp(Self::MIN_BAR_WIDTH, Self::MAX_BAR_WIDTH);
        if (new_width - old_width).abs() <= 1e-6 {
            return false;
        }
        let anchor_index = self.x_to_index(anchor_x, plot_left, plot_width, total_bars);
        let last = total_bars as f32 - 1.0;
        let right = plot_left + plot_width;
        let new_right_offset = (right - anchor_x) / new_width - 0.5 - (last - anchor_index);
        if !new_right_offset.is_finite() {
            return false;
        }
        self.bar_width = new_width;
        let (lo, hi) = self.offset_bounds(plot_width, total_bars);
        self.right_offset = new_right_offset.clamp(lo, hi);
        true
    }

    /// Pans the chart content by dragging it `delta_x` pixels (positive = drag right, showing
    /// older bars). Returns `true` when the offset changed.
    pub fn pan_pixels(&mut self, delta_x: f32, plot_width: f32, total_bars: usize) -> bool {
        if !delta_x.is_finite() || delta_x == 0.0 {
            return false;
        }
        let new_offset = self.safe_right_offset() - delta_x / self.safe_bar_width();
        if !new_offset.is_finite() {
            return false;
        }
        self.set_right_offset(new_offset, plot_width, total_bars)
    }

    /// Pans by whole or fractional bar slots: positive `delta_bars` moves forward in time
    /// (newer bars), negative moves back toward older bars.
    pub fn pan_bars(&mut self, delta_bars: f32, plot_width: f32, total_bars: usize) -> bool {
        if !delta_bars.is_finite() || delta_bars == 0.0 {
            return false;
        }
        self.set_right_offset(
            self.safe_right_offset() + delta_bars,
            plot_width,
            total_bars,
        )
    }

    /// Fits all bars into `plot_width` (clamped to the bar-width bounds) and restores the
    /// default right margin.
    pub fn fit_all(&mut self, plot_width: f32, total_bars: usize) {
        self.right_offset = Self::DEFAULT_RIGHT_OFFSET;
        if total_bars == 0 || !plot_width.is_finite() || plot_width <= 0.0 {
            self.bar_width = Self::DEFAULT_BAR_WIDTH;
            return;
        }
        let slots = total_bars as f32 + Self::DEFAULT_RIGHT_OFFSET;
        self.bar_width =
            (plot_width / slots.max(1.0)).clamp(Self::MIN_BAR_WIDTH, Self::MAX_BAR_WIDTH);
    }
}

/// Computes the step used to extrapolate time to fractional bar index for a series.
///
/// Uses the spacing between the last two bar slots when positive and finite, otherwise 60 s.
pub(crate) fn series_bar_step_ms(series: &SeriesData) -> i64 {
    let total = series.total_slots();
    if total >= 2 {
        if series.irregular_time {
            let first = series.sample_at(0).map(|bar| bar.time);
            let last = series.sample_at(total - 1).map(|bar| bar.time);
            if let (Some(first), Some(last)) = (first, last) {
                let span = i128::from(last) - i128::from(first);
                if span > 0 {
                    let step = span / (total as i128 - 1);
                    if step > 0 {
                        return i64::try_from(step).unwrap_or(i64::MAX);
                    }
                }
            }
        }
        let last = series.sample_at(total - 1).map(|bar| bar.time);
        let previous = series.sample_at(total - 2).map(|bar| bar.time);
        if let (Some(last), Some(previous)) = (last, previous) {
            let step = last - previous;
            if step > 0 {
                return step;
            }
        }
    }
    60_000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_price_mapping_round_trips_and_flips_y() {
        let scale = PriceScale {
            auto: false,
            min: 100.0,
            max: 200.0,
            log: false,
            padding: 0.08,
            ..PriceScale::default()
        };
        let top = 10.0;
        let height = 200.0;
        assert!((scale.price_to_y(200.0, top, height) - 10.0).abs() < 1e-4);
        assert!((scale.price_to_y(100.0, top, height) - 210.0).abs() < 1e-4);
        assert!((scale.price_to_y(150.0, top, height) - 110.0).abs() < 1e-4);
        assert!((scale.y_to_price(110.0, top, height) - 150.0).abs() < 1e-4);
        assert!((scale.y_to_price(10.0, top, height) - 200.0).abs() < 1e-6);
        assert!((scale.y_to_price(210.0, top, height) - 100.0).abs() < 1e-6);
        // Extrapolation beyond the plot.
        assert!((scale.price_to_y(250.0, top, height) - (-90.0)).abs() < 1e-3);
        assert!((scale.y_to_price(-90.0, top, height) - 250.0).abs() < 1e-3);
        // Non-finite inputs stay finite.
        assert!((scale.price_to_y(f64::NAN, top, height) - 110.0).abs() < 1e-4);
        assert_eq!(scale.price_to_y(150.0, top, 0.0), top);
        assert!((scale.y_to_price(f32::NAN, top, height) - 150.0).abs() < 1e-4);
    }

    #[test]
    fn log_price_mapping_is_logarithmic_and_maps_non_positive_to_bottom() {
        let scale = PriceScale {
            auto: false,
            min: 1.0,
            max: 100.0,
            log: true,
            padding: 0.0,
            ..PriceScale::default()
        };
        let top = 0.0;
        let height = 100.0;
        assert!(scale.effective_log());
        assert!((scale.price_to_y(100.0, top, height) - 0.0).abs() < 1e-4);
        assert!((scale.price_to_y(1.0, top, height) - 100.0).abs() < 1e-4);
        assert!((scale.price_to_y(10.0, top, height) - 50.0).abs() < 1e-4);
        assert!((scale.y_to_price(50.0, top, height) - 10.0).abs() < 1e-3);
        assert!((scale.y_to_price(25.0, top, height) - 31.622_776).abs() < 1e-3);
        assert_eq!(scale.price_to_y(0.0, top, height), 100.0);
        assert_eq!(scale.price_to_y(-5.0, top, height), 100.0);
        assert!((scale.y_to_price(0.0, top, height) - 100.0).abs() < 1e-3);
        assert!((scale.y_to_price(100.0, top, height) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn auto_fit_pads_ranges_and_handles_degenerate_inputs() {
        let mut scale = PriceScale::new();
        assert!(scale.auto);
        scale.auto_fit(100.0, 200.0);
        // 8% of 100 on each side.
        assert!((scale.min - 92.0).abs() < 1e-4);
        assert!((scale.max - 208.0).abs() < 1e-4);
        // Flat ranges widen around the value.
        scale.auto_fit(50.0, 50.0);
        assert!(scale.min < 50.0 && scale.max > 50.0);
        assert!(scale.max - scale.min > 0.0);
        // Reversed bounds are ordered.
        scale.auto_fit(10.0, 5.0);
        assert!(scale.min < 5.0 && scale.max > 10.0);
        // Non-finite bounds reset to the placeholder range.
        scale.auto_fit(f64::NAN, f64::INFINITY);
        assert_eq!((scale.min, scale.max), (0.0, 1.0));
        // Padding is clamped.
        let mut padded = PriceScale {
            padding: 10.0,
            ..PriceScale::new()
        };
        padded.auto_fit(0.0, 10.0);
        assert!((padded.min - (-5.0)).abs() < 1e-4);
        assert!((padded.max - 15.0).abs() < 1e-4);
        let mut zero_pad = PriceScale {
            padding: 0.0,
            ..PriceScale::new()
        };
        zero_pad.auto_fit(10.0, 20.0);
        assert_eq!((zero_pad.min, zero_pad.max), (10.0, 20.0));
    }

    #[test]
    fn log_auto_fit_handles_non_positive_data() {
        let mut scale = PriceScale::new();
        scale.set_log(true);
        scale.auto_fit(0.0, 100.0);
        assert!(scale.min > 0.0 && scale.min < 0.1);
        assert!(scale.max > 100.0);
        assert!(scale.effective_log());
        scale.auto_fit(-5.0, -1.0);
        assert_eq!((scale.min, scale.max), (0.01, 1.0));
        scale.auto_fit(10.0, 10.0);
        assert!(scale.min > 0.0 && scale.min < 10.0 && scale.max > 10.0);
        assert_eq!(
            scale.decimals_hint(),
            decimals_for_range(scale.min, scale.max)
        );
    }

    #[test]
    fn manual_bounds_and_degenerate_ranges_are_safe() {
        let mut scale = PriceScale::new();
        assert!(!scale.set_manual(f64::NAN, 10.0));
        assert!(!scale.set_manual(10.0, 10.0));
        assert!(!scale.set_manual(20.0, 10.0));
        assert!(scale.auto, "failed set_manual leaves the scale untouched");
        assert!(scale.set_manual(10.0, 20.0));
        assert!(!scale.auto);
        scale.enable_auto();
        assert!(scale.auto);
        let broken = PriceScale {
            auto: false,
            min: f64::NAN,
            max: f64::NAN,
            log: false,
            padding: 0.08,
            ..PriceScale::default()
        };
        let (lo, hi) = broken.sanitized();
        assert!(lo.is_finite() && hi.is_finite() && hi > lo);
        assert!(broken.price_to_y(5.0, 0.0, 100.0).is_finite());
        let inverted = PriceScale {
            auto: false,
            min: 5.0,
            max: 5.0,
            log: false,
            padding: 0.08,
            ..PriceScale::default()
        };
        let (lo, hi) = inverted.sanitized();
        assert!(hi > lo);
        let log_zero = PriceScale {
            auto: false,
            min: 0.0,
            max: 0.0,
            log: true,
            padding: 0.08,
            ..PriceScale::default()
        };
        assert!(log_zero.price_to_y(1.0, 0.0, 50.0).is_finite());
        assert!(log_zero.y_to_price(10.0, 0.0, 50.0).is_finite());
        // Extreme mixed finite/non-finite bounds stay finite and ordered.
        for (min, max, log) in [
            (f64::MAX, f64::NAN, false),
            (f64::NAN, f64::NEG_INFINITY, false),
            (f64::NAN, f64::MAX, false),
            (f64::MIN, f64::INFINITY, false),
            (f64::MAX, f64::MAX, false),
            (f64::MAX, f64::NAN, true),
            (f64::NEG_INFINITY, f64::INFINITY, false),
        ] {
            let extreme = PriceScale {
                auto: false,
                min,
                max,
                log,
                padding: 0.08,
                ..PriceScale::default()
            };
            let (lo, hi) = extreme.sanitized();
            assert!(lo.is_finite() && hi.is_finite() && hi > lo, "{lo} {hi}");
            assert!(extreme.price_to_y(1.0, 0.0, 100.0).is_finite());
            assert!(extreme.y_to_price(50.0, 0.0, 100.0).is_finite());
            assert!(extreme.y_to_price(f32::MAX, 0.0, 100.0).is_finite());
            assert!(extreme.y_to_price(f32::MIN, 0.0, 100.0).is_finite());
        }
    }

    #[test]
    fn price_zoom_keeps_the_anchor_price_fixed_and_switches_to_manual() {
        let mut scale = PriceScale {
            auto: false,
            min: 100.0,
            max: 200.0,
            log: false,
            padding: 0.08,
            ..PriceScale::default()
        };
        let (top, height) = (0.0, 100.0);
        let anchor_price = scale.y_to_price(25.0, top, height);
        assert!(scale.zoom_at(25.0, 2.0, top, height));
        assert!(!scale.auto);
        assert!((scale.y_to_price(25.0, top, height) - anchor_price).abs() < 1e-6);
        assert!(scale.max - scale.min < 100.0, "zoomed in narrows the range");
        assert!(!scale.zoom_at(25.0, 0.0, top, height));
        assert!(!scale.zoom_at(25.0, f32::NAN, top, height));
        assert!(!scale.zoom_at(25.0, 2.0, top, 0.0));
        // Zooming out with factor < 1 widens.
        let mut wide = PriceScale {
            auto: false,
            min: 100.0,
            max: 200.0,
            log: false,
            padding: 0.08,
            ..PriceScale::default()
        };
        assert!(wide.zoom_at(50.0, 0.5, top, height));
        assert!((wide.max - wide.min - 200.0).abs() < 1e-6);
        // Log zoom preserves the anchor price.
        let mut log = PriceScale {
            auto: false,
            min: 1.0,
            max: 1000.0,
            log: true,
            padding: 0.0,
            ..PriceScale::default()
        };
        let anchor = log.y_to_price(30.0, top, height);
        assert!(log.zoom_at(30.0, 2.5, top, height));
        assert!((log.y_to_price(30.0, top, height) - anchor).abs() / anchor < 1e-5);
    }

    #[test]
    fn price_pan_shifts_the_range_with_the_drag_direction() {
        let mut scale = PriceScale {
            auto: false,
            min: 100.0,
            max: 200.0,
            log: false,
            padding: 0.08,
            ..PriceScale::default()
        };
        assert!(scale.pan_pixels(10.0, 0.0, 100.0));
        // Dragging content down by 10 px shifts the visible window up by 10 price units.
        assert!((scale.min - 110.0).abs() < 1e-4);
        assert!((scale.max - 210.0).abs() < 1e-4);
        assert!(!scale.pan_pixels(0.0, 0.0, 100.0));
        assert!(!scale.pan_pixels(f32::NAN, 0.0, 100.0));
        assert!(!scale.pan_pixels(10.0, 0.0, 0.0));
    }

    #[test]
    fn time_scale_index_round_trips_with_extrapolation() {
        let scale = TimeScale::new();
        let (left, width, total) = (100.0, 800.0, 100usize);
        for index in [-5.0f32, 0.0, 12.5, 99.0, 150.0] {
            let x = scale.index_to_x(index, left, width, total);
            let back = scale.x_to_index(x, left, width, total);
            assert!(
                (back - index).abs() < 1e-3,
                "index {index} -> x {x} -> {back}"
            );
        }
        // The newest bar sits right_offset + half a slot left of the right edge.
        let newest_x = scale.index_to_x(99.0, left, width, total);
        let expected = left + width - (scale.right_offset + 0.5) * scale.bar_width;
        assert!((newest_x - expected).abs() < 1e-3);
        // Empty series still maps invertibly.
        let empty_x = scale.index_to_x(0.0, left, width, 0);
        assert!((scale.x_to_index(empty_x, left, width, 0) - 0.0).abs() < 1e-3);
        assert_eq!(
            scale.index_to_x(0.0, 0.0, 800.0, 10),
            scale.index_to_x(0.0, 0.0, 800.0, 10)
        );
    }

    #[test]
    fn time_zoom_keeps_the_anchored_bar_under_the_cursor() {
        let mut scale = TimeScale::new();
        let (left, width, total) = (0.0, 800.0, 200usize);
        let anchor_x = 300.0;
        let anchor_index = scale.x_to_index(anchor_x, left, width, total);
        assert!(scale.zoom_at(anchor_x, 1.5, left, width, total));
        assert!((scale.bar_width - 12.0).abs() < 1e-4);
        let after = scale.x_to_index(anchor_x, left, width, total);
        assert!(
            (after - anchor_index).abs() < 0.05,
            "anchor drifted: {anchor_index} -> {after}"
        );
        // Zoom bounds clamp bar width.
        let mut tiny = TimeScale::with_bar_width(TimeScale::MIN_BAR_WIDTH);
        assert!(!tiny.zoom_at(anchor_x, 0.1, left, width, total));
        let mut huge = TimeScale::with_bar_width(TimeScale::MAX_BAR_WIDTH);
        assert!(!huge.zoom_at(anchor_x, 10.0, left, width, total));
        assert!(!scale.zoom_at(anchor_x, 0.0, left, width, total));
        assert!(!scale.zoom_at(f32::NAN, 1.5, left, width, total));
    }

    #[test]
    fn time_pan_and_offset_clamping_follow_bounds() {
        let mut scale = TimeScale::new();
        let (width, total) = (800.0, 50usize);
        // Drag content right reveals older bars (offset decreases).
        assert!(scale.pan_pixels(80.0, width, total));
        assert_eq!(scale.right_offset, 6.0 - 10.0);
        assert!(scale.pan_pixels(-100_000.0, width, total));
        assert_eq!(scale.right_offset, 99.0); // 100 visible slots: newest bar at the left edge
        assert!(scale.pan_pixels(1_000_000.0, width, total));
        assert_eq!(scale.right_offset, -(49.0)); // oldest bar at the right edge
        assert!(!scale.pan_pixels(0.0, width, total));
        assert!(!scale.pan_pixels(f32::NAN, width, total));
        assert!(scale.pan_bars(10.0, width, total));
        assert_eq!(scale.right_offset, -39.0);

        let mut fit = TimeScale::new();
        fit.fit_all(width, total);
        // 800 / (50 + 6) = 14.2857 px per bar; default margin restored.
        assert!((fit.bar_width - 800.0 / 56.0).abs() < 1e-4);
        assert_eq!(fit.right_offset, TimeScale::DEFAULT_RIGHT_OFFSET);
        fit.fit_all(width, 0);
        assert_eq!(fit.bar_width, TimeScale::DEFAULT_BAR_WIDTH);
        fit.fit_all(width, 1_000_000);
        assert_eq!(fit.bar_width, TimeScale::MIN_BAR_WIDTH);

        // Long series: panning far right stops with the oldest bar at the left edge.
        let mut long = TimeScale::with_bar_width(10.0);
        long.right_offset = 0.0;
        assert!(long.pan_pixels(1_000_000.0, 500.0, 1_000));
        assert_eq!(long.right_offset, 50.0 - 1_000.0);
        assert_eq!(long.data_range(500.0, 1_000), Some((0, 50)));
        // The default margin is never clamped for long series or an empty series.
        assert_eq!(TimeScale::new().clamp_right_offset(800.0, 1_000), 6.0);
        assert_eq!(TimeScale::new().clamp_right_offset(800.0, 0), 6.0);
    }

    #[test]
    fn visible_range_and_data_range_report_visible_bars() {
        let mut scale = TimeScale::new();
        scale.bar_width = 10.0;
        scale.right_offset = 6.0;
        let (low, high) = scale.visible_index_range(500.0, 100);
        // 50 slots visible; rightmost = 99 + 6 + 0.5 = 105.5, leftmost = 55.5.
        assert!((high - 105.5).abs() < 1e-4);
        assert!((low - 55.5).abs() < 1e-4);
        assert_eq!(scale.data_range(500.0, 100), Some((55, 99)));
        // Panned far left: nothing visible.
        scale.right_offset = -500.0;
        assert_eq!(scale.data_range(500.0, 100), None);
        assert_eq!(scale.data_range(500.0, 0), None);
        assert_eq!(scale.data_range(0.0, 100), None);
        // Empty series with default scale returns None.
        assert_eq!(TimeScale::new().data_range(500.0, 0), None);
    }

    #[test]
    fn bar_step_uses_last_two_slots_or_default() {
        use ochart_core::{ClosedBar, FormingBar};
        let bar = |time| ClosedBar::new(time, 10.0, 11.0, 9.0, 10.5, 1.0).expect("bar");
        let empty = SeriesData::new("E", crate::model::SeriesKind::Line, Vec::new());
        assert_eq!(series_bar_step_ms(&empty), 60_000);
        let single = SeriesData::new("S", crate::model::SeriesKind::Line, vec![bar(0)]);
        assert_eq!(series_bar_step_ms(&single), 60_000);
        let two = SeriesData::new(
            "T",
            crate::model::SeriesKind::Line,
            vec![bar(0), bar(300_000)],
        );
        assert_eq!(series_bar_step_ms(&two), 300_000);
        let mut forming = SeriesData::new(
            "F",
            crate::model::SeriesKind::Line,
            vec![bar(0), bar(900_000)],
        );
        forming.forming =
            Some(FormingBar::new(960_000, 10.0, 11.0, 9.0, 10.5, 1.0).expect("forming"));
        assert_eq!(series_bar_step_ms(&forming), 60_000);
    }
    #[test]
    fn inverted_scale_flips_y_mapping_and_zoom_round_trips() {
        let mut scale = PriceScale::manual(100.0, 200.0)
            .expect("manual")
            .with_invert(true);
        assert!(scale.invert);
        assert!((scale.price_to_y(200.0, 0.0, 100.0) - 100.0).abs() < 1e-4);
        assert!((scale.price_to_y(100.0, 0.0, 100.0) - 0.0).abs() < 1e-4);
        let anchor = scale.y_to_price(30.0, 0.0, 100.0);
        assert!((anchor - 130.0).abs() < 1e-4);
        assert!(scale.zoom_at(30.0, 1.5, 0.0, 100.0));
        assert!(!scale.auto);
        assert!((scale.y_to_price(30.0, 0.0, 100.0) - anchor).abs() / anchor < 1e-6);
    }

    #[test]
    fn scale_modes_change_axis_labels() {
        let mut scale = PriceScale::manual(90.0, 110.0).expect("manual");
        assert_eq!(scale.display_label(100.0, 2, Some(100.0)), "100.00");
        scale.set_mode(PriceScaleMode::Percent);
        assert_eq!(scale.display_label(110.0, 2, Some(100.0)), "+10.00%");
        assert_eq!(scale.display_label(90.0, 2, Some(100.0)), "-10.00%");
        scale.set_mode(PriceScaleMode::IndexedTo100);
        assert_eq!(scale.display_label(110.0, 2, Some(100.0)), "110.00");
        assert!(!scale.log);
        scale.set_log(true);
        assert_eq!(scale.mode, PriceScaleMode::Logarithmic);
        assert!(scale.log);
        assert_eq!(scale.display_label(110.0, 2, Some(100.0)), "110.00");
    }
    #[test]
    fn inverted_price_pan_shifts_range_and_switches_to_manual() {
        let mut scale = PriceScale::manual(100.0, 200.0)
            .expect("manual")
            .with_invert(true);
        let before = scale.price_to_y(150.0, 0.0, 100.0);
        assert!((before - 50.0).abs() < 1e-4);
        assert!(scale.pan_pixels(10.0, 0.0, 100.0));
        assert!(!scale.auto);
        assert!((scale.min - 90.0).abs() < 1e-4);
        assert!((scale.max - 190.0).abs() < 1e-4);
        // The dragged content moves with the pointer delta in pixel space.
        assert!((scale.price_to_y(150.0, 0.0, 100.0) - 60.0).abs() < 1e-4);
        assert!((scale.y_to_price(50.0, 0.0, 100.0) - 140.0).abs() < 1e-4);
        assert!(!scale.pan_pixels(f32::NAN, 0.0, 100.0));
        assert!(!scale.pan_pixels(0.0, 0.0, 100.0));
    }
}
