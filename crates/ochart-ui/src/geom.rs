//! Logical layout geometry (device-independent pixels, "DIP").
//!
//! Every widget is built and laid out in logical units. The UI toolkit converts logical
//! rectangles to physical pixels (`logical * dpi_scale`) only when emitting display-list items
//! and semantics bounds. Pointer coordinates arriving in [`InputEvent`](ochart_platform::InputEvent)
//! are physical pixels and are divided by `dpi_scale` before hit-testing.

/// Insets (padding or margins) in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Insets {
    /// Left inset.
    pub left: f32,
    /// Top inset.
    pub top: f32,
    /// Right inset.
    pub right: f32,
    /// Bottom inset.
    pub bottom: f32,
}

impl Insets {
    /// Zero insets.
    pub const ZERO: Self = Self {
        left: 0.0,
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
    };

    /// Uniform insets on all four sides.
    pub const fn all(value: f32) -> Self {
        Self {
            left: value,
            top: value,
            right: value,
            bottom: value,
        }
    }

    /// Horizontal and vertical insets.
    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self {
            left: horizontal,
            top: vertical,
            right: horizontal,
            bottom: vertical,
        }
    }

    /// Insets from individual sides.
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Total horizontal inset.
    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    /// Total vertical inset.
    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
}

/// Rectangle in logical pixels (top-left origin, `y` down).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct LRect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl LRect {
    /// Creates a rectangle from its top-left corner and size.
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Right edge (`x + w`).
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    /// Bottom edge (`y + h`).
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// True when width and height are strictly positive.
    pub fn is_empty(&self) -> bool {
        !(self.w > 0.0 && self.h > 0.0)
    }

    /// Half-open containment test.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }

    /// Shrinks the rectangle by `insets`, clamping width and height at zero.
    pub fn shrink(&self, insets: Insets) -> Self {
        Self {
            x: self.x + insets.left,
            y: self.y + insets.top,
            w: (self.w - insets.horizontal()).max(0.0),
            h: (self.h - insets.vertical()).max(0.0),
        }
    }

    /// Expands the rectangle on every side by `amount` (negative shrinks).
    pub fn expand(&self, amount: f32) -> Self {
        Self {
            x: self.x - amount,
            y: self.y - amount,
            w: (self.w + 2.0 * amount).max(0.0),
            h: (self.h + 2.0 * amount).max(0.0),
        }
    }

    /// Returns the overlapping region with positive area, if any.
    pub fn intersect(&self, other: &Self) -> Option<Self> {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        let w = right - left;
        let h = bottom - top;
        if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 {
            Some(Self::new(left, top, w, h))
        } else {
            None
        }
    }

    /// Moves the rectangle by `(dx, dy)`.
    pub fn translated(&self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            ..*self
        }
    }

    /// Clamps the rectangle to the non-negative quadrant with finite values.
    pub fn sanitized(&self) -> Self {
        let finite = |value: f32| if value.is_finite() { value } else { 0.0 };
        Self {
            x: finite(self.x),
            y: finite(self.y),
            w: finite(self.w).max(0.0),
            h: finite(self.h).max(0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_helpers() {
        let rect = LRect::new(10.0, 20.0, 100.0, 40.0);
        assert_eq!(rect.right(), 110.0);
        assert_eq!(rect.bottom(), 60.0);
        assert!(rect.contains(10.0, 20.0));
        assert!(!rect.contains(110.0, 30.0));
        let inner = rect.shrink(Insets::all(5.0));
        assert_eq!(inner, LRect::new(15.0, 25.0, 90.0, 30.0));
        assert_eq!(rect.expand(5.0), LRect::new(5.0, 15.0, 110.0, 50.0));
        assert_eq!(
            rect.intersect(&LRect::new(100.0, 50.0, 50.0, 50.0)),
            Some(LRect::new(100.0, 50.0, 10.0, 10.0))
        );
        assert_eq!(rect.intersect(&LRect::new(200.0, 0.0, 5.0, 5.0)), None);
        assert!(LRect::new(0.0, 0.0, 0.0, 10.0).is_empty());
        assert_eq!(
            rect.translated(2.0, 3.0),
            LRect::new(12.0, 23.0, 100.0, 40.0)
        );
        assert_eq!(Insets::symmetric(2.0, 4.0).horizontal(), 4.0);
        assert_eq!(Insets::new(1.0, 2.0, 3.0, 4.0).vertical(), 6.0);
    }
}
