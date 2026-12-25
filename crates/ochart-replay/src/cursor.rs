//! Replay speed presets and the public cursor snapshot.

use std::fmt;

use ochart_core::ClosedBar;

use crate::view::ReplayView;

/// Playback speed presets. At `multiplier() == 1` one bar is revealed per base interval;
/// higher speeds reveal proportionally more bars for the same elapsed time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Speed {
    /// 1x: one bar per base interval.
    #[default]
    X1,
    /// 2x.
    X2,
    /// 5x.
    X5,
    /// 10x.
    X10,
    /// 50x.
    X50,
}

impl Speed {
    /// All presets in ascending order.
    pub const ALL: [Self; 5] = [Self::X1, Self::X2, Self::X5, Self::X10, Self::X50];

    /// Reveal rate relative to 1x.
    pub const fn multiplier(self) -> u32 {
        match self {
            Self::X1 => 1,
            Self::X2 => 2,
            Self::X5 => 5,
            Self::X10 => 10,
            Self::X50 => 50,
        }
    }

    /// Short label used by replay controls (`"1x"`, `"2x"`, `"5x"`, `"10x"`, `"50x"`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::X1 => "1x",
            Self::X2 => "2x",
            Self::X5 => "5x",
            Self::X10 => "10x",
            Self::X50 => "50x",
        }
    }

    /// Next faster preset, saturating at `X50`.
    pub const fn next(self) -> Self {
        match self {
            Self::X1 => Self::X2,
            Self::X2 => Self::X5,
            Self::X5 => Self::X10,
            Self::X10 | Self::X50 => Self::X50,
        }
    }

    /// Next slower preset, saturating at `X1`.
    pub const fn previous(self) -> Self {
        match self {
            Self::X1 | Self::X2 => Self::X1,
            Self::X5 => Self::X2,
            Self::X10 => Self::X5,
            Self::X50 => Self::X10,
        }
    }
}

impl fmt::Display for Speed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// Snapshot of the replay state for the UI and tests.
///
/// `revealed` counts visible bars (`0..=total`); the cursor bar is index `revealed - 1` when
/// `revealed > 0`. `buffering` is true when playback is waiting for more bars to become
/// available (`available < total` and the cursor has caught up with what is loaded).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReplayCursor {
    /// Number of bars revealed so far.
    pub revealed: usize,
    /// Total number of bars in the replay series.
    pub total: usize,
    /// True while the scheduler is playing.
    pub playing: bool,
    /// Current playback speed.
    pub speed: Speed,
    /// True when playback is stalled waiting for more available bars.
    pub buffering: bool,
}

impl ReplayCursor {
    /// Index of the cursor bar (the last revealed bar), or `None` when nothing is revealed.
    pub const fn cursor_index(&self) -> Option<usize> {
        if self.revealed == 0 {
            None
        } else {
            Some(self.revealed - 1)
        }
    }

    /// True when every bar in the series has been revealed.
    pub const fn at_end(&self) -> bool {
        self.revealed >= self.total
    }

    /// Revealed fraction in `0.0..=1.0` (0.0 for an empty series).
    pub fn progress(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.revealed.min(self.total) as f32 / self.total as f32).clamp(0.0, 1.0)
        }
    }

    /// Builds a view over `bars` restricted to this cursor's revealed count.
    pub fn view<'a>(&self, bars: &'a [ClosedBar]) -> ReplayView<'a> {
        ReplayView::new(bars, self.revealed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_presets_expose_multipliers_labels_and_neighbours() {
        let multipliers: Vec<u32> = Speed::ALL.iter().map(|speed| speed.multiplier()).collect();
        assert_eq!(multipliers, vec![1, 2, 5, 10, 50]);
        let labels: Vec<String> = Speed::ALL.iter().map(ToString::to_string).collect();
        assert_eq!(labels, vec!["1x", "2x", "5x", "10x", "50x"]);
        assert_eq!(Speed::default(), Speed::X1);
        assert_eq!(Speed::X1.next(), Speed::X2);
        assert_eq!(Speed::X10.next(), Speed::X50);
        assert_eq!(Speed::X50.next(), Speed::X50);
        assert_eq!(Speed::X50.previous(), Speed::X10);
        assert_eq!(Speed::X1.previous(), Speed::X1);
        assert_eq!(Speed::X2.previous(), Speed::X1);
    }

    #[test]
    fn cursor_snapshot_reports_progress_and_bar_index() {
        let cursor = ReplayCursor {
            revealed: 25,
            total: 100,
            playing: true,
            speed: Speed::X5,
            buffering: false,
        };
        assert_eq!(cursor.cursor_index(), Some(24));
        assert!(!cursor.at_end());
        assert!((cursor.progress() - 0.25).abs() < f32::EPSILON);
        let empty = ReplayCursor::default();
        assert_eq!(empty.cursor_index(), None);
        assert!(empty.at_end());
        assert_eq!(empty.progress(), 0.0);
    }
}
