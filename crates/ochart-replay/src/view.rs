//! Read-only replay window over closed bars.

use ochart_core::ClosedBar;

/// A view of closed bars restricted to the replay cursor.
///
/// The view exposes exactly `bars[..revealed]`. The last exposed bar is the cursor bar and is
/// treated as closed; bars after the cursor are unreachable through this type. The full series
/// length is available as [`ReplayView::total`] for progress display only.
#[derive(Debug, Clone, Copy)]
pub struct ReplayView<'a> {
    bars: &'a [ClosedBar],
    revealed: usize,
}

impl<'a> ReplayView<'a> {
    /// Creates a view exposing the first `revealed` bars of `bars` (clamped to `bars.len()`).
    pub fn new(bars: &'a [ClosedBar], revealed: usize) -> Self {
        Self {
            bars,
            revealed: revealed.min(bars.len()),
        }
    }

    /// Number of bars visible in this view.
    pub const fn len(&self) -> usize {
        self.revealed
    }

    /// True when no bars are revealed (the cursor sits before the first bar).
    pub const fn is_empty(&self) -> bool {
        self.revealed == 0
    }

    /// Visible closed bars, ordered by ascending time. The last element is the cursor bar.
    pub fn bars(&self) -> &'a [ClosedBar] {
        &self.bars[..self.revealed]
    }

    /// Iterates over the visible bars in ascending time order.
    pub fn iter(&self) -> std::slice::Iter<'a, ClosedBar> {
        self.bars().iter()
    }

    /// Returns the visible bar at `index`, or `None` past the cursor.
    pub fn get(&self, index: usize) -> Option<&'a ClosedBar> {
        self.bars().get(index)
    }

    /// First visible bar, if any.
    pub fn first(&self) -> Option<&'a ClosedBar> {
        self.bars().first()
    }

    /// Cursor bar: the last revealed bar, treated as closed.
    pub fn last(&self) -> Option<&'a ClosedBar> {
        self.bars().last()
    }

    /// Total number of bars in the underlying series (visible plus not yet revealed).
    pub const fn total(&self) -> usize {
        self.bars.len()
    }

    /// Number of bars still hidden after the cursor.
    pub const fn remaining(&self) -> usize {
        self.bars.len() - self.revealed
    }

    /// True when every bar in the series is exposed.
    pub const fn at_end(&self) -> bool {
        self.revealed >= self.bars.len()
    }

    /// Open time of the cursor bar, if any.
    pub fn cursor_time(&self) -> Option<i64> {
        self.last().map(ClosedBar::time)
    }
}

impl<'a> IntoIterator for ReplayView<'a> {
    type Item = &'a ClosedBar;
    type IntoIter = std::slice::Iter<'a, ClosedBar>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &ReplayView<'a> {
    type Item = &'a ClosedBar;
    type IntoIter = std::slice::Iter<'a, ClosedBar>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl PartialEq for ReplayView<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.revealed == other.revealed && self.bars() == other.bars()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bars(count: usize) -> Vec<ClosedBar> {
        (0..count)
            .map(|index| {
                let price = 10.0 + index as f64;
                ClosedBar::new(
                    index as i64 * 60_000,
                    price,
                    price + 1.0,
                    price - 0.5,
                    price + 0.25,
                    1.0,
                )
                .expect("valid bar")
            })
            .collect()
    }

    #[test]
    fn view_exposes_only_bars_up_to_the_cursor() {
        let source = bars(10);
        let view = ReplayView::new(&source, 4);
        assert_eq!(view.len(), 4);
        assert!(!view.is_empty());
        assert_eq!(view.total(), 10);
        assert_eq!(view.remaining(), 6);
        assert!(!view.at_end());
        let visible = view.bars();
        assert_eq!(visible.len(), 4);
        assert_eq!(visible[0].time(), 0);
        assert_eq!(visible[3].time(), 180_000);
        assert_eq!(view.last().map(ClosedBar::time), Some(180_000));
        assert_eq!(view.first().map(ClosedBar::time), Some(0));
        assert_eq!(view.cursor_time(), Some(180_000));
        assert!(view.get(4).is_none());
        assert_eq!(view.iter().count(), 4);
        assert!(view.iter().all(|bar| bar.time() <= 180_000));
        assert_eq!(view.into_iter().count(), 4);
        assert_eq!((&view).into_iter().count(), 4);
    }

    #[test]
    fn view_clamps_revealed_and_handles_empty_inputs() {
        let source = bars(3);
        let clamped = ReplayView::new(&source, 99);
        assert_eq!(clamped.len(), 3);
        assert!(clamped.at_end());
        assert_eq!(clamped.remaining(), 0);
        assert_eq!(clamped.last().map(ClosedBar::time), Some(120_000));
        let empty_source: Vec<ClosedBar> = Vec::new();
        let empty = ReplayView::new(&empty_source, 5);
        assert!(empty.is_empty());
        assert_eq!(empty.len(), 0);
        assert_eq!(empty.total(), 0);
        assert!(empty.at_end());
        assert!(empty.last().is_none());
        assert!(empty.first().is_none());
        assert_eq!(empty.get(0), None);
        assert_eq!(empty.cursor_time(), None);
        let zero = ReplayView::new(&source, 0);
        assert!(zero.is_empty());
        assert_eq!(zero.len(), 0);
        assert_eq!(zero.remaining(), 3);
        assert!(!zero.at_end());
        assert_ne!(zero, clamped);
        assert_eq!(zero, ReplayView::new(&source, 0));
    }
}
