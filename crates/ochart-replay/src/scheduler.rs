//! Elapsed-time replay scheduler.

use ochart_core::ClosedBar;

use crate::cursor::{ReplayCursor, Speed};
use crate::view::ReplayView;

/// Default wall-clock time between reveals at 1x: one bar per second.
pub const DEFAULT_BASE_INTERVAL_MS: u64 = 1_000;

/// Decides how many bars are revealed as wall-clock time passes.
///
/// The scheduler is a pure state machine: every mutating method takes the caller's monotonic
/// clock reading in milliseconds (`u64`) and performs no clock, thread or timer calls itself.
/// Calling [`ReplayScheduler::play`] starts a timing segment anchored at the given instant and
/// revealed count; [`ReplayScheduler::advance`] computes
///
/// `target = anchor_revealed + floor((now - anchor_ms) * speed / base_interval_ms)`
///
/// and returns the number of newly revealed bars. Repeated or delayed calls for the same
/// instant are idempotent, so timer jitter, sleeps and stalls never skip or duplicate a bar.
///
/// # Buffering and auto-pause
///
/// `available` is the number of bars currently loaded (`<= total`). When the computed target
/// exceeds what is available, the scheduler reveals up to `available`, sets `buffering = true`
/// while keeping `playing = true`, and re-anchors at the stall instant so that data arriving
/// later resumes at the normal rate instead of bursting. When the cursor reaches `total` the
/// scheduler clears `playing` and `buffering` (auto-pause at end).
#[derive(Debug, Clone)]
pub struct ReplayScheduler {
    base_interval_ms: u64,
    total: usize,
    available: usize,
    revealed: usize,
    speed: Speed,
    playing: bool,
    buffering: bool,
    anchor_ms: u64,
    anchor_revealed: usize,
}

impl ReplayScheduler {
    /// Creates a paused scheduler for a fully available series of `total` bars at 1x with the
    /// default base interval ([`DEFAULT_BASE_INTERVAL_MS`]).
    pub fn new(total: usize) -> Self {
        Self::with_timing(total, DEFAULT_BASE_INTERVAL_MS)
    }

    /// Creates a paused scheduler with a custom wall-clock interval between reveals at 1x.
    ///
    /// Intervals below 1 ms are clamped to 1 ms.
    pub fn with_timing(total: usize, base_interval_ms: u64) -> Self {
        Self {
            base_interval_ms: base_interval_ms.max(1),
            total,
            available: total,
            revealed: 0,
            speed: Speed::X1,
            playing: false,
            buffering: false,
            anchor_ms: 0,
            anchor_revealed: 0,
        }
    }

    /// Creates a paused scheduler where only `available` of `total` bars are loaded yet.
    pub fn with_availability(total: usize, available: usize, base_interval_ms: u64) -> Self {
        let mut scheduler = Self::with_timing(total, base_interval_ms);
        scheduler.available = available.min(total);
        scheduler
    }

    /// Resets the cursor to zero revealed bars and pauses playback, keeping total, availability,
    /// speed and timing configuration.
    pub fn reset(&mut self) {
        self.revealed = 0;
        self.playing = false;
        self.buffering = false;
        self.anchor_ms = 0;
        self.anchor_revealed = 0;
    }

    /// Base interval in milliseconds between reveals at 1x.
    pub const fn base_interval_ms(&self) -> u64 {
        self.base_interval_ms
    }

    /// Total number of bars in the replay series.
    pub const fn total(&self) -> usize {
        self.total
    }

    /// Number of bars currently loaded and revealable.
    pub const fn available(&self) -> usize {
        self.available
    }

    /// Number of bars revealed so far.
    pub const fn revealed(&self) -> usize {
        self.revealed
    }

    /// True while playback is active (including while buffering).
    pub const fn playing(&self) -> bool {
        self.playing
    }

    /// True while playback is stalled waiting for more available bars.
    pub const fn buffering(&self) -> bool {
        self.buffering
    }

    /// Current playback speed.
    pub const fn speed(&self) -> Speed {
        self.speed
    }

    /// Snapshot of the cursor state for the UI.
    pub const fn cursor(&self) -> ReplayCursor {
        ReplayCursor {
            revealed: self.revealed,
            total: self.total,
            playing: self.playing,
            speed: self.speed,
            buffering: self.buffering,
        }
    }

    /// Builds a [`ReplayView`] exposing only the currently revealed bars of `bars`.
    pub fn view<'a>(&self, bars: &'a [ClosedBar]) -> ReplayView<'a> {
        ReplayView::new(bars, self.revealed)
    }

    /// Starts or resumes playback anchored at `now_ms`.
    ///
    /// Calling `play` while already playing is a no-op (the anchor is preserved). Playing at the
    /// end of the series is a no-op; the scheduler stays paused. If the cursor has caught up with
    /// the currently available bars while more bars exist, playback starts in the buffering state.
    pub fn play(&mut self, now_ms: u64) {
        if self.playing {
            // Already playing: preserve the anchor, cursor and buffering state.
            return;
        }
        if self.revealed >= self.total {
            self.buffering = false;
            return;
        }
        self.playing = true;
        self.anchor_ms = now_ms;
        self.anchor_revealed = self.revealed;
        self.buffering = self.revealed >= self.available;
    }

    /// Pauses playback immediately. No further bars are revealed until `play` or `step` is called.
    pub fn pause(&mut self) {
        self.playing = false;
        self.buffering = false;
    }

    /// Toggles between paused and playing at `now_ms`.
    pub fn toggle(&mut self, now_ms: u64) {
        if self.playing {
            self.pause();
        } else {
            self.play(now_ms);
        }
    }

    /// Changes the playback speed, preserving the cursor position at `now_ms`.
    ///
    /// When playing, bars due under the old speed up to `now_ms` are revealed first, then the
    /// new speed takes effect from `now_ms` without skipping or duplicating bars.
    pub fn set_speed(&mut self, speed: Speed, now_ms: u64) {
        if self.playing {
            let _ = self.advance(now_ms);
        }
        self.speed = speed;
        self.anchor_ms = now_ms;
        self.anchor_revealed = self.revealed;
    }

    /// Advances playback to `now_ms` and returns how many bars were newly revealed.
    ///
    /// Returns `0` when paused, when no whole bar is due yet, or when the clock reading does not
    /// advance past the current anchor.
    pub fn advance(&mut self, now_ms: u64) -> usize {
        if !self.playing || now_ms <= self.anchor_ms {
            return 0;
        }
        let elapsed = u128::from(now_ms - self.anchor_ms);
        let due = elapsed.saturating_mul(u128::from(self.speed.multiplier()))
            / u128::from(self.base_interval_ms);
        if due == 0 {
            return 0;
        }
        let due = usize::try_from(due).unwrap_or(usize::MAX);
        let target = self.anchor_revealed.saturating_add(due);
        let limit = self.available.min(self.total);
        let capped = target.min(limit);
        if capped <= self.revealed {
            // Blocked at the availability boundary: drop excess elapsed time so that data
            // arriving later resumes at the normal reveal rate.
            if self.revealed < self.total && self.revealed >= limit {
                self.buffering = true;
                self.anchor_ms = now_ms;
                self.anchor_revealed = self.revealed;
            }
            return 0;
        }
        let delta = capped - self.revealed;
        self.revealed = capped;
        if self.revealed >= self.total {
            self.playing = false;
            self.buffering = false;
            self.anchor_ms = now_ms;
            self.anchor_revealed = self.revealed;
        } else if self.revealed >= self.available {
            self.buffering = true;
            self.anchor_ms = now_ms;
            self.anchor_revealed = self.revealed;
        }
        delta
    }

    /// Reveals at most one additional bar regardless of the play state, returning `true` when a
    /// bar was revealed. The timing anchor is reset to `now_ms` so playback continues cleanly.
    ///
    /// Returns `false` at the end of the series. When the cursor is at `available < total` the
    /// scheduler enters the buffering state.
    pub fn step(&mut self, now_ms: u64) -> bool {
        let limit = self.available.min(self.total);
        self.anchor_ms = now_ms;
        if self.revealed >= limit {
            self.anchor_revealed = self.revealed;
            if self.revealed < self.total {
                self.buffering = self.playing || self.revealed >= self.available;
            }
            return false;
        }
        self.revealed += 1;
        self.anchor_revealed = self.revealed;
        if self.revealed >= self.total {
            self.playing = false;
            self.buffering = false;
        } else {
            self.buffering = self.playing && self.revealed >= self.available;
        }
        true
    }

    /// Jumps to a revealed-bar count (clamped to `total` and currently available bars).
    ///
    /// Seeking does not change whether the scheduler is playing. If `revealed > available` while
    /// more bars exist the target is clamped to `available`. While playing, reaching or passing
    /// the loaded edge sets `buffering` immediately (before the next timing interval elapses);
    /// seeking back below `available` clears it again. While paused, `buffering` stays false
    /// until `play` is called.
    pub fn seek(&mut self, revealed: usize, now_ms: u64) {
        let requested = revealed.min(self.total);
        let limit = self.available.min(self.total);
        self.revealed = requested.min(limit);
        self.anchor_ms = now_ms;
        self.anchor_revealed = self.revealed;
        if self.revealed >= self.total {
            self.playing = false;
            self.buffering = false;
        } else {
            self.buffering = self.playing && self.revealed >= self.available;
        }
    }

    /// Updates the total number of bars in the series at `now_ms`.
    ///
    /// When the series was fully loaded (`available == total`) before the update, the new bars
    /// are treated as loaded too: `available` mirrors the new `total`. If only part of the
    /// previous series was available, `available` is kept (clamped to the new `total`).
    /// Extending the series lets playback resume; shrinking clamps the cursor and auto-pauses
    /// when it lands on the new end.
    pub fn set_total(&mut self, total: usize, now_ms: u64) {
        let was_fully_available = self.available >= self.total;
        self.total = total;
        if was_fully_available {
            self.available = total;
        } else {
            self.available = self.available.min(total);
        }
        if self.revealed > self.available {
            self.revealed = self.available;
        }
        self.anchor_ms = now_ms;
        self.anchor_revealed = self.revealed;
        if self.revealed >= self.total {
            self.playing = false;
            self.buffering = false;
        } else {
            self.buffering = self.playing && self.revealed >= self.available;
        }
    }

    /// Updates how many bars are available to reveal at `now_ms` (clamped to `total`).
    ///
    /// Buffering clears as soon as more bars are available than revealed; the reveal rate
    /// restarts from `now_ms` and the current cursor so no bars are skipped.
    pub fn set_available(&mut self, available: usize, now_ms: u64) {
        self.available = available.min(self.total);
        if self.revealed > self.available {
            self.revealed = self.available;
        }
        self.anchor_ms = now_ms;
        self.anchor_revealed = self.revealed;
        if self.revealed >= self.total {
            self.playing = false;
            self.buffering = false;
        } else {
            self.buffering = self.playing && self.revealed >= self.available;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bars(count: usize) -> Vec<ClosedBar> {
        (0..count)
            .map(|index| {
                let price = 100.0 + (index as f64 * 0.25).sin() * 5.0;
                ClosedBar::new(
                    index as i64 * 60_000,
                    price,
                    price + 1.0,
                    price - 1.0,
                    price + 0.5,
                    10.0 + index as f64,
                )
                .expect("valid bar")
            })
            .collect()
    }

    #[test]
    fn elapsed_time_controls_reveals_for_each_speed() {
        for speed in Speed::ALL {
            let mut scheduler = ReplayScheduler::with_timing(1_000, 1_000);
            scheduler.set_speed(speed, 0);
            scheduler.play(0);
            let step = 1_000 / u64::from(speed.multiplier());
            assert_eq!(scheduler.advance(step - 1), 0, "no bar before one interval");
            assert_eq!(
                scheduler.advance(step),
                1,
                "{speed} reveals one bar at its interval"
            );
            assert_eq!(scheduler.advance(step), 0, "same instant is idempotent");
            assert_eq!(
                scheduler.advance(step * 3),
                2,
                "{speed} reveals from elapsed time"
            );
            assert_eq!(scheduler.revealed(), 3);
        }
    }

    #[test]
    fn ten_thousand_bars_are_deterministic_across_runs_speeds_and_tick_granularity() {
        const TOTAL: usize = 10_000;
        fn run(
            total: usize,
            speed: Speed,
            tick_ms: u64,
            checkpoint_every: u64,
        ) -> (Vec<usize>, Vec<(u64, usize)>) {
            let mut scheduler = ReplayScheduler::with_timing(total, 1_000);
            scheduler.set_speed(speed, 0);
            scheduler.play(0);
            let mut events = vec![0usize; total];
            let mut checkpoints = Vec::new();
            let mut now = 0u64;
            let mut last = 0usize;
            loop {
                now += tick_ms;
                let delta = scheduler.advance(now);
                for slot in &mut events[last..last + delta] {
                    *slot += 1;
                }
                last += delta;
                assert_eq!(scheduler.revealed(), last);
                if now.is_multiple_of(checkpoint_every) {
                    checkpoints.push((now, scheduler.revealed()));
                }
                if !scheduler.playing() {
                    break;
                }
                assert!(now < 60_000_000, "playback must terminate");
            }
            assert_eq!(last, total);
            assert!(
                events.iter().all(|&count| count == 1),
                "every bar revealed exactly once"
            );
            assert!(scheduler.cursor().at_end());
            assert!(!scheduler.buffering());
            (events, checkpoints)
        }

        for speed in Speed::ALL {
            let (events_a, checkpoints_a) = run(TOTAL, speed, 100, 5_000);
            let (events_b, checkpoints_b) = run(TOTAL, speed, 250, 5_000);
            let (events_c, checkpoints_c) = run(TOTAL, speed, 100, 5_000);
            assert_eq!(
                events_a, events_c,
                "same input yields identical per-bar events"
            );
            assert_eq!(checkpoints_a, checkpoints_c);
            assert_eq!(events_b.len(), TOTAL);
            // Coarser ticks see the same wall-clock cursor at every shared checkpoint.
            for (time, revealed) in &checkpoints_a {
                if time.is_multiple_of(250) {
                    let coarse = checkpoints_b
                        .iter()
                        .find(|(coarse_time, _)| coarse_time == time)
                        .map(|(_, revealed)| *revealed);
                    assert_eq!(coarse, Some(*revealed), "speed {speed} at {time} ms");
                }
            }
            // The cursor is monotonic across checkpoints.
            assert!(checkpoints_a.windows(2).all(|pair| pair[0].1 <= pair[1].1));
        }
    }

    #[test]
    fn stall_catch_up_reveals_each_due_bar_without_skipping_or_duplicating() {
        let mut scheduler = ReplayScheduler::new(20);
        assert_eq!(
            scheduler.advance(1_000),
            0,
            "paused scheduler never advances"
        );
        scheduler.play(0);
        assert_eq!(scheduler.advance(0), 0);
        assert_eq!(scheduler.advance(500), 0);
        // The UI thread stalled for five seconds: the next tick catches up exactly five bars.
        assert_eq!(scheduler.advance(5_500), 5);
        assert_eq!(scheduler.revealed(), 5);
        assert_eq!(scheduler.advance(5_500), 0, "same instant is idempotent");
        assert_eq!(scheduler.advance(6_000), 1);
        assert_eq!(scheduler.revealed(), 6);
        assert_eq!(
            scheduler.advance(5_000),
            0,
            "backwards clock reading is ignored"
        );
        assert_eq!(scheduler.revealed(), 6);
    }

    #[test]
    fn pause_stops_immediately_and_resume_continues_from_cursor() {
        let mut scheduler = ReplayScheduler::new(100);
        scheduler.play(0);
        assert_eq!(scheduler.advance(1_500), 1);
        scheduler.pause();
        assert!(!scheduler.playing());
        assert!(!scheduler.buffering());
        assert_eq!(scheduler.advance(1_000_000), 0);
        assert_eq!(scheduler.revealed(), 1);
        scheduler.play(1_000_000);
        assert_eq!(scheduler.advance(1_000_999), 0);
        assert_eq!(scheduler.advance(1_001_000), 1);
        assert_eq!(scheduler.revealed(), 2);
        scheduler.toggle(1_001_000);
        assert!(!scheduler.playing());
        scheduler.toggle(1_001_000);
        assert!(scheduler.playing());
        assert_eq!(scheduler.advance(1_002_000), 1);
        assert_eq!(scheduler.revealed(), 3);
    }

    #[test]
    fn auto_pause_triggers_when_the_last_bar_is_revealed() {
        let mut scheduler = ReplayScheduler::new(3);
        scheduler.play(0);
        assert_eq!(scheduler.advance(2_500), 2);
        assert!(scheduler.playing());
        assert_eq!(scheduler.advance(3_000), 1);
        assert_eq!(scheduler.revealed(), 3);
        assert!(!scheduler.playing(), "auto-paused at end");
        assert!(!scheduler.buffering());
        assert!(scheduler.cursor().at_end());
        assert_eq!(scheduler.advance(10_000), 0);
        scheduler.play(10_000);
        assert!(!scheduler.playing(), "playing at end is a no-op");
    }

    #[test]
    fn buffering_holds_the_cursor_until_more_bars_become_available() {
        let mut scheduler = ReplayScheduler::with_availability(10, 3, 1_000);
        scheduler.play(0);
        assert_eq!(scheduler.advance(5_000), 3);
        assert_eq!(scheduler.revealed(), 3);
        assert!(scheduler.playing());
        assert!(scheduler.buffering());
        assert_eq!(scheduler.advance(7_000), 0);
        assert!(scheduler.buffering());
        // Two more bars arrive; the stalled time is not converted into a burst.
        scheduler.set_available(5, 7_000);
        assert!(!scheduler.buffering());
        assert_eq!(scheduler.advance(7_500), 0);
        assert_eq!(scheduler.advance(8_000), 1);
        assert_eq!(scheduler.revealed(), 4);
        assert_eq!(scheduler.advance(9_000), 1);
        assert_eq!(scheduler.revealed(), 5);
        assert!(scheduler.buffering(), "caught up with availability again");
        assert!(scheduler.playing());
        // The series is revealed to be longer than originally known and the remaining bars load.
        scheduler.set_total(8, 9_000);
        assert_eq!(scheduler.advance(10_000), 0, "still only 5 bars available");
        scheduler.set_available(8, 10_000);
        assert_eq!(scheduler.advance(11_000), 1);
        assert_eq!(scheduler.advance(12_000), 1);
        assert_eq!(scheduler.advance(13_000), 1);
        assert_eq!(scheduler.revealed(), 8);
        assert!(!scheduler.playing());
        assert!(!scheduler.buffering());
    }

    #[test]
    fn step_and_seek_clamp_and_reanchor() {
        let mut scheduler = ReplayScheduler::new(10);
        assert!(scheduler.step(0));
        assert_eq!(scheduler.revealed(), 1);
        scheduler.seek(5, 100);
        assert_eq!(scheduler.revealed(), 5);
        assert!(scheduler.step(100));
        assert_eq!(scheduler.revealed(), 6);
        scheduler.seek(999, 100);
        assert_eq!(scheduler.revealed(), 10);
        assert!(!scheduler.step(100));
        scheduler.seek(0, 200);
        assert_eq!(scheduler.revealed(), 0);
        scheduler.play(200);
        assert!(scheduler.step(300));
        assert_eq!(scheduler.revealed(), 1);
        assert_eq!(
            scheduler.advance(1_000),
            0,
            "step re-anchored the timer at 300 ms"
        );
        assert_eq!(scheduler.advance(1_300), 1);
        assert!(!scheduler.playing() || scheduler.revealed() == 2);
    }

    #[test]
    fn seek_beyond_available_enters_buffering() {
        let mut scheduler = ReplayScheduler::with_availability(10, 4, 1_000);
        scheduler.play(0);
        scheduler.seek(8, 100);
        assert_eq!(scheduler.revealed(), 4);
        assert!(scheduler.buffering());
        scheduler.set_available(10, 100);
        assert!(!scheduler.buffering());
        assert_eq!(scheduler.advance(1_100), 1);
        assert_eq!(scheduler.revealed(), 5);
    }

    #[test]
    fn speed_change_reveals_due_bars_first_and_never_duplicates() {
        let mut scheduler = ReplayScheduler::new(1_000);
        scheduler.play(0);
        assert_eq!(scheduler.advance(2_000), 2);
        scheduler.set_speed(Speed::X10, 2_000);
        assert_eq!(scheduler.revealed(), 2);
        assert_eq!(scheduler.advance(2_050), 0);
        assert_eq!(scheduler.advance(2_100), 1);
        assert_eq!(scheduler.revealed(), 3);
        assert_eq!(scheduler.advance(2_300), 2);
        assert_eq!(scheduler.revealed(), 5);
        assert_eq!(scheduler.cursor().speed, Speed::X10);
    }

    #[test]
    fn view_never_exposes_bars_past_the_cursor() {
        let series = bars(10_000);
        let mut scheduler = ReplayScheduler::new(series.len());
        scheduler.seek(37, 0);
        let view = scheduler.view(&series);
        assert_eq!(view.len(), 37);
        assert_eq!(view.bars().len(), 37);
        // A canary consumer only ever sees bars up to the cursor bar.
        let mut max_time_seen = i64::MIN;
        let mut count = 0usize;
        for bar in &view {
            max_time_seen = max_time_seen.max(bar.time());
            count += 1;
        }
        assert_eq!(count, 37);
        assert_eq!(max_time_seen, series[36].time());
        assert_eq!(view.last().map(ClosedBar::time), Some(series[36].time()));
        assert_eq!(view.cursor_time(), Some(36 * 60_000));
        assert!(view.iter().all(|bar| bar.time() <= series[36].time()));
        // The full series is longer, but nothing after the cursor is reachable.
        assert_eq!(view.total(), 10_000);
        assert!(scheduler.step(1_000));
        let view = scheduler.view(&series);
        assert_eq!(view.len(), 38);
        assert_eq!(view.last().map(ClosedBar::time), Some(series[37].time()));
        assert_eq!(scheduler.cursor().view(&series).len(), 38);
    }

    #[test]
    fn empty_series_and_tiny_intervals_are_safe() {
        let mut empty = ReplayScheduler::new(0);
        empty.play(0);
        assert!(!empty.playing());
        assert_eq!(empty.advance(10_000), 0);
        assert!(!empty.step(1));
        assert_eq!(empty.revealed(), 0);
        assert!(empty.cursor().at_end());
        let series: Vec<ClosedBar> = Vec::new();
        assert!(empty.view(&series).is_empty());

        let mut fast = ReplayScheduler::with_timing(5, 0);
        assert_eq!(fast.base_interval_ms(), 1);
        fast.play(0);
        assert_eq!(fast.advance(1_000), 5);
        assert!(!fast.playing());
        assert_eq!(DEFAULT_BASE_INTERVAL_MS, 1_000);
        assert_eq!(
            ReplayScheduler::new(5).base_interval_ms(),
            DEFAULT_BASE_INTERVAL_MS
        );
    }

    #[test]
    fn play_while_playing_is_a_noop_that_preserves_anchor_and_buffering_state() {
        let mut scheduler = ReplayScheduler::new(20);
        scheduler.play(0);
        assert_eq!(scheduler.advance(1_500), 1);
        scheduler.play(1_500);
        assert!(scheduler.playing(), "second play must not pause");
        assert!(!scheduler.buffering());
        assert_eq!(scheduler.revealed(), 1);
        // The anchor is still t=0: by t=2000 exactly two bars are due in total.
        assert_eq!(scheduler.advance(2_000), 1);
        assert_eq!(scheduler.revealed(), 2);
        scheduler.play(1_000);
        assert_eq!(scheduler.advance(3_000), 1);
        assert_eq!(scheduler.revealed(), 3);
        assert!(scheduler.playing());

        // Play at the end stays paused and never restarts playback.
        let mut finished = ReplayScheduler::new(2);
        finished.play(0);
        assert_eq!(finished.advance(2_000), 2);
        assert!(!finished.playing());
        finished.play(10_000);
        assert!(!finished.playing());
        assert!(!finished.buffering());
        assert_eq!(finished.revealed(), 2);
        assert_eq!(finished.advance(20_000), 0);

        // Play while buffering is a no-op too: buffering and the anchor are preserved.
        let mut buffered = ReplayScheduler::with_availability(20, 3, 1_000);
        buffered.play(0);
        assert_eq!(buffered.advance(5_000), 3);
        assert!(buffered.playing() && buffered.buffering());
        buffered.play(5_000);
        assert!(buffered.playing());
        assert!(buffered.buffering());
        assert_eq!(
            buffered.advance(6_000),
            0,
            "anchor was not reset by the second play"
        );
        buffered.set_available(6, 6_000);
        assert!(!buffered.buffering());
        assert_eq!(buffered.advance(7_000), 1);
        assert_eq!(buffered.revealed(), 4);
        assert!(buffered.playing());
    }

    #[test]
    fn seek_to_loaded_edge_while_playing_reports_buffering_immediately() {
        let mut scheduler = ReplayScheduler::with_availability(10, 4, 1_000);
        scheduler.play(0);
        scheduler.seek(4, 100);
        let cursor = scheduler.cursor();
        assert_eq!(cursor.revealed, 4);
        assert!(cursor.playing);
        assert!(
            cursor.buffering,
            "cursor at available with more bars buffers at once"
        );
        assert_eq!(scheduler.advance(500), 0);
        assert!(scheduler.buffering());
        scheduler.set_available(6, 500);
        assert!(!scheduler.buffering());
        assert_eq!(scheduler.advance(1_000), 0);
        assert_eq!(scheduler.advance(1_500), 1);
        assert_eq!(scheduler.revealed(), 5);
        // Seeking to the loaded edge buffers at once; seeking below available clears it again.
        assert_eq!(scheduler.revealed(), 5);
        scheduler.seek(6, 1_500);
        assert!(scheduler.playing());
        assert!(scheduler.buffering());
        scheduler.seek(5, 1_600);
        assert!(scheduler.playing());
        assert!(!scheduler.buffering());
        // Seeking past available while playing clamps and buffers.
        scheduler.seek(9, 1_700);
        assert_eq!(scheduler.revealed(), 6);
        assert!(scheduler.buffering());
        assert!(scheduler.playing());

        // While paused, buffering is only entered when playback starts.
        let mut paused = ReplayScheduler::with_availability(10, 4, 1_000);
        paused.seek(4, 0);
        assert_eq!(paused.revealed(), 4);
        assert!(!paused.buffering());
        paused.play(0);
        assert!(paused.playing());
        assert!(paused.buffering());
        paused.pause();
        assert!(!paused.buffering());
    }

    #[test]
    fn set_total_mirrors_available_when_the_series_was_fully_loaded() {
        let mut scheduler = ReplayScheduler::new(3);
        scheduler.set_total(10, 0);
        assert_eq!(scheduler.total(), 10);
        assert_eq!(
            scheduler.available(),
            10,
            "new bars are loaded when the series was complete"
        );
        scheduler.play(0);
        assert_eq!(scheduler.advance(5_000), 5);
        assert_eq!(scheduler.revealed(), 5);
        assert!(scheduler.playing());
        assert!(!scheduler.buffering());

        // Partial availability is preserved when the series grows, and clamped when it shrinks.
        let mut partial = ReplayScheduler::with_availability(10, 3, 1_000);
        partial.set_total(20, 0);
        assert_eq!(partial.total(), 20);
        assert_eq!(partial.available(), 3);
        partial.set_total(2, 0);
        assert_eq!((partial.total(), partial.available()), (2, 2));

        // Extending a fully loaded, auto-paused series keeps the cursor and lets play resume.
        let mut finished = ReplayScheduler::new(3);
        finished.play(0);
        assert_eq!(finished.advance(3_000), 3);
        assert!(!finished.playing());
        finished.set_total(10, 3_000);
        assert_eq!(
            (finished.revealed(), finished.available(), finished.total()),
            (3, 10, 10)
        );
        assert!(
            !finished.playing(),
            "extending the series does not auto-resume"
        );
        finished.play(3_000);
        assert_eq!(finished.advance(5_000), 2);
        assert_eq!(finished.revealed(), 5);
    }

    #[test]
    fn reset_clears_cursor_and_playback_state() {
        let mut scheduler = ReplayScheduler::new(50);
        scheduler.play(0);
        assert_eq!(scheduler.advance(10_000), 10);
        scheduler.reset();
        let cursor = scheduler.cursor();
        assert_eq!(cursor.revealed, 0);
        assert_eq!(cursor.total, 50);
        assert!(!cursor.playing);
        assert!(!cursor.buffering);
        assert_eq!(scheduler.advance(20_000), 0);
        scheduler.play(20_000);
        assert_eq!(scheduler.advance(21_000), 1);
        assert_eq!(scheduler.revealed(), 1);
    }
}
