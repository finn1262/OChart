//! Basic 2D geometry types used by display-list items.

/// A point in physical pixel coordinates (top-left origin, `y` down).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    /// Horizontal coordinate in pixels.
    pub x: f32,
    /// Vertical coordinate in pixels.
    pub y: f32,
}

impl Point {
    /// Creates a point from its coordinates.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// True when both coordinates are finite numbers.
    pub fn is_finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// An axis-aligned rectangle in physical pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width; values `<= 0` describe an empty rectangle.
    pub w: f32,
    /// Height; values `<= 0` describe an empty rectangle.
    pub h: f32,
}

impl Rect {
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

    /// True when width or height is not strictly positive (also true for NaN).
    pub fn is_empty(&self) -> bool {
        !(self.w > 0.0 && self.h > 0.0)
    }

    /// True when all four fields are finite and the rectangle has positive area.
    pub fn is_finite_non_empty(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.w.is_finite()
            && self.h.is_finite()
            && self.w > 0.0
            && self.h > 0.0
    }

    /// Half-open containment test: left/top edges are inside, right/bottom edges outside.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        if self.is_empty() {
            return false;
        }
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }

    /// Shrinks the rectangle by `amount` on every side, clamping width and height at zero.
    ///
    /// Non-finite amounts leave the rectangle unchanged.
    pub fn inset(&self, amount: f32) -> Rect {
        if !amount.is_finite() {
            return *self;
        }
        Rect::new(
            self.x + amount,
            self.y + amount,
            (self.w - 2.0 * amount).max(0.0),
            (self.h - 2.0 * amount).max(0.0),
        )
    }

    /// Intersection with another rectangle, or `None` when either is empty, non-finite or
    /// they do not overlap with positive area.
    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        if !self.is_finite_non_empty() || !other.is_finite_non_empty() {
            return None;
        }
        let right = self.right();
        let bottom = self.bottom();
        let other_right = other.right();
        let other_bottom = other.bottom();
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let intersect_right = right.min(other_right);
        let intersect_bottom = bottom.min(other_bottom);
        let w = intersect_right - left;
        let h = intersect_bottom - top;
        if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 {
            Some(Rect::new(left, top, w, h))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_edges_and_containment_are_half_open() {
        let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
        assert_eq!(rect.right(), 40.0);
        assert_eq!(rect.bottom(), 60.0);
        assert!(rect.contains(10.0, 20.0));
        assert!(rect.contains(39.9, 59.9));
        assert!(!rect.contains(40.0, 30.0));
        assert!(!rect.contains(20.0, 60.0));
        assert!(!Rect::new(0.0, 0.0, 0.0, 10.0).contains(0.0, 5.0));
        assert!(!Rect::new(f32::NAN, 0.0, 10.0, 10.0).contains(5.0, 5.0));
    }

    #[test]
    fn inset_shrinks_and_clamps() {
        let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
        assert_eq!(rect.inset(5.0), Rect::new(15.0, 25.0, 20.0, 30.0));
        let clamped = rect.inset(100.0);
        assert_eq!(clamped, Rect::new(110.0, 120.0, 0.0, 0.0));
        assert!(clamped.is_empty());
        assert_eq!(rect.inset(f32::NAN), rect);
    }

    #[test]
    fn intersect_returns_positive_overlap_only() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(5.0, 4.0, 10.0, 10.0);
        assert_eq!(a.intersect(&b), Some(Rect::new(5.0, 4.0, 5.0, 6.0)));
        assert_eq!(a.intersect(&Rect::new(10.0, 0.0, 5.0, 5.0)), None);
        assert_eq!(a.intersect(&Rect::new(20.0, 20.0, 5.0, 5.0)), None);
        assert_eq!(a.intersect(&Rect::new(f32::NAN, 0.0, 5.0, 5.0)), None);
        assert_eq!(Rect::new(0.0, 0.0, 0.0, 10.0).intersect(&a), None);
    }

    #[test]
    fn finite_non_empty_checks_all_fields() {
        assert!(Rect::new(1.0, 2.0, 3.0, 4.0).is_finite_non_empty());
        assert!(!Rect::new(1.0, 2.0, 0.0, 4.0).is_finite_non_empty());
        assert!(!Rect::new(1.0, 2.0, 3.0, f32::INFINITY).is_finite_non_empty());
        assert!(Rect::new(1.0, 2.0, 3.0, 4.0).is_finite_non_empty());
    }
}
