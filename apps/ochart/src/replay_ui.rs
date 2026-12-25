//! Replay controller: wraps `ochart_replay`'s cursor/scheduler/view for the app, resolves
//! replay start positions and jump-to-date inputs, and buffers live updates separately while
//! replay is active so they never leak into the revealed cursor view.

use ochart_core::{BarUpdate, ClosedBar, FormingBar, SeriesKey};
use ochart_replay::{DEFAULT_BASE_INTERVAL_MS, ReplayCursor, ReplayScheduler, ReplayView, Speed};

use ochart_core::civil::TimeZone;

use crate::state::FeedState;

/// Maximum number of bars accepted by a bar-number jump/start input.
pub const MAX_REPLAY_START_BARS: usize = 10_000_000;
/// Digit-only inputs at or above this value are treated as Unix epoch milliseconds instead of a
/// 1-based bar number (values around 1973 and later in milliseconds exceed it).
pub const UNIX_MS_THRESHOLD: u64 = 10_000_000_000;

/// Replay start choices offered by the start dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayStartMode {
    /// Start with the first bar as the cursor.
    FirstBar,
    /// Start paused at the current last bar (auto-paused at the end).
    LastBar,
    /// Start at the bar resolved from the date / Unix-ms / bar-number input.
    DateOrBar,
}

impl ReplayStartMode {
    /// All modes in menu order.
    pub const ALL: [Self; 3] = [Self::FirstBar, Self::LastBar, Self::DateOrBar];

    /// Label shown in the start-mode dropdown.
    pub const fn label(self) -> &'static str {
        match self {
            Self::FirstBar => "First bar",
            Self::LastBar => "Current last bar",
            Self::DateOrBar => "Date, Unix ms or bar #",
        }
    }
}

/// Draft state of the replay start dialog and the jump-to-date input in the replay bar.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplayUiState {
    /// Selected start mode in the start dialog.
    pub start_mode: ReplayStartMode,
    /// Start date / Unix ms / bar number text.
    pub start_input: String,
    /// Validation error shown in the start dialog.
    pub start_error: Option<String>,
    /// Jump-to-date input text in the replay bar.
    pub jump_input: String,
}

impl Default for ReplayUiState {
    fn default() -> Self {
        Self {
            start_mode: ReplayStartMode::FirstBar,
            start_input: String::new(),
            start_error: None,
            jump_input: String::new(),
        }
    }
}

/// Live updates that arrived while replay was active and must be applied after exit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReplayLiveBuffer {
    /// Closed bars in arrival order (validated again when applied on exit).
    pub closed: Vec<ClosedBar>,
    /// Latest forming bar received while replay was active.
    pub forming: Option<FormingBar>,
    /// Number of updates rejected by replay buffering (e.g. invalid/duplicate).
    pub dropped: usize,
}

impl ReplayLiveBuffer {
    /// True when no live update was buffered.
    pub fn is_empty(&self) -> bool {
        self.closed.is_empty() && self.forming.is_none()
    }

    /// Number of buffered updates (closed bars + optional forming).
    pub fn len(&self) -> usize {
        self.closed.len() + usize::from(self.forming.is_some())
    }
}

/// A replay session before it is started; describes what to reveal.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplaySession {
    /// Pane slot being replayed.
    pub pane: usize,
    /// Series key of the replayed pane.
    pub series: SeriesKey,
    /// Feed state to restore when replay exits.
    pub previous_feed_state: FeedState,
    /// Number of bars available at start.
    pub total_bars: usize,
}

/// Result of leaving replay: what was buffered and which state to restore.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplayExit {
    /// Pane slot that was replayed.
    pub pane: usize,
    /// Series key of the replayed pane.
    pub series: Option<SeriesKey>,
    /// Feed state captured when replay started.
    pub previous_feed_state: FeedState,
    /// Live updates received during replay.
    pub buffered: ReplayLiveBuffer,
}

/// App replay controller built on `ochart_replay::ReplayScheduler`.
#[derive(Clone, Debug)]
pub struct ReplayController {
    active: bool,
    pane: usize,
    series: Option<SeriesKey>,
    previous_feed_state: FeedState,
    scheduler: ReplayScheduler,
    base_clock_ms: i64,
    last_clock_ms: i64,
    buffer: ReplayLiveBuffer,
}

impl Default for ReplayController {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayController {
    /// Creates an inactive controller with the default replay pace (one bar per second at 1x).
    pub fn new() -> Self {
        Self {
            active: false,
            pane: 0,
            series: None,
            previous_feed_state: FeedState::Live,
            scheduler: ReplayScheduler::with_timing(0, DEFAULT_BASE_INTERVAL_MS),
            base_clock_ms: 0,
            last_clock_ms: 0,
            buffer: ReplayLiveBuffer::default(),
        }
    }

    /// True while a replay session is active (playing or paused).
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Pane slot being replayed while active.
    pub fn pane(&self) -> usize {
        self.pane
    }

    /// Series key of the replayed pane, when active.
    pub fn series(&self) -> Option<&SeriesKey> {
        self.series.as_ref()
    }

    /// Starts a replay session over `total` bars with `start_revealed` bars visible
    /// (`1..=total` clamped). The session starts paused.
    pub fn start(
        &mut self,
        session: &ReplaySession,
        start_revealed: usize,
        base_interval_ms: u64,
        now_ms: i64,
    ) {
        let total = session.total_bars;
        let mut scheduler = ReplayScheduler::with_timing(total, base_interval_ms.max(1));
        let start = start_revealed.clamp(usize::from(total > 0), total);
        scheduler.seek(start, 0);
        self.active = true;
        self.pane = session.pane;
        self.series = Some(session.series.clone());
        self.previous_feed_state = session.previous_feed_state;
        self.scheduler = scheduler;
        self.base_clock_ms = now_ms;
        self.last_clock_ms = now_ms;
        self.buffer = ReplayLiveBuffer::default();
    }

    /// Stops the session and returns the exit descriptor with any buffered live updates.
    pub fn exit(&mut self) -> ReplayExit {
        let exit = ReplayExit {
            pane: self.pane,
            series: self.series.clone(),
            previous_feed_state: self.previous_feed_state,
            buffered: std::mem::take(&mut self.buffer),
        };
        self.active = false;
        self.series = None;
        self.scheduler = ReplayScheduler::with_timing(0, DEFAULT_BASE_INTERVAL_MS);
        self.buffer = ReplayLiveBuffer::default();
        exit
    }

    /// Relative monotonic clock reading in milliseconds for the scheduler.
    fn relative_ms(&mut self, now_ms: i64) -> u64 {
        let now = now_ms.max(self.last_clock_ms);
        let elapsed = now.saturating_sub(self.base_clock_ms).max(0);
        u64::try_from(elapsed).unwrap_or(u64::MAX)
    }

    /// Snapshot of the replay cursor for UI and tests.
    pub fn cursor(&self) -> ReplayCursor {
        self.scheduler.cursor()
    }

    /// Number of revealed bars.
    pub fn revealed(&self) -> usize {
        self.scheduler.revealed()
    }

    /// Number of bars available to reveal (`<= total`).
    pub fn available(&self) -> usize {
        self.scheduler.available()
    }

    /// Total bars in the replayed series.
    pub fn total(&self) -> usize {
        self.scheduler.total()
    }

    /// True while playing (including buffering).
    pub fn playing(&self) -> bool {
        self.scheduler.playing()
    }

    /// True while playback is stalled at the availability edge.
    pub fn buffering(&self) -> bool {
        self.scheduler.buffering()
    }

    /// Current playback speed preset.
    pub fn speed(&self) -> Speed {
        self.scheduler.speed()
    }

    /// Base interval in milliseconds between reveals at 1x.
    pub fn base_interval_ms(&self) -> u64 {
        self.scheduler.base_interval_ms()
    }

    /// Live updates buffered during the session.
    pub fn buffered(&self) -> &ReplayLiveBuffer {
        &self.buffer
    }

    /// Advances the scheduler to `now_ms`; returns the number of newly revealed bars.
    pub fn advance(&mut self, now_ms: i64) -> usize {
        if !self.active {
            self.last_clock_ms = self.last_clock_ms.max(now_ms);
            return 0;
        }
        let relative = self.relative_ms(now_ms);
        self.last_clock_ms = self.last_clock_ms.max(now_ms);
        self.scheduler.advance(relative)
    }

    /// Starts or resumes playback at `now_ms`.
    pub fn play(&mut self, now_ms: i64) {
        if !self.active {
            return;
        }
        let relative = self.relative_ms(now_ms);
        self.last_clock_ms = self.last_clock_ms.max(now_ms);
        self.scheduler.play(relative);
    }

    /// Pauses playback immediately.
    pub fn pause(&mut self) {
        self.scheduler.pause();
    }

    /// Toggles play/pause at `now_ms`.
    pub fn toggle(&mut self, now_ms: i64) {
        if self.scheduler.playing() {
            self.pause();
        } else {
            self.play(now_ms);
        }
    }

    /// Reveals one additional bar regardless of the play state.
    pub fn step(&mut self, now_ms: i64) -> bool {
        if !self.active {
            return false;
        }
        let relative = self.relative_ms(now_ms);
        self.last_clock_ms = self.last_clock_ms.max(now_ms);
        self.scheduler.step(relative)
    }

    /// Hides the cursor bar (steps back by one revealed bar). Returns true when the cursor moved.
    pub fn step_back(&mut self, now_ms: i64) -> bool {
        if !self.active || self.scheduler.revealed() <= 1 {
            return false;
        }
        let relative = self.relative_ms(now_ms);
        self.last_clock_ms = self.last_clock_ms.max(now_ms);
        let target = self.scheduler.revealed().saturating_sub(1);
        self.scheduler.seek(target, relative);
        true
    }

    /// Changes the playback speed, preserving the cursor position without skipping or
    /// duplicating bars.
    pub fn set_speed(&mut self, speed: Speed, now_ms: i64) {
        if !self.active {
            return;
        }
        let relative = self.relative_ms(now_ms);
        self.last_clock_ms = self.last_clock_ms.max(now_ms);
        self.scheduler.set_speed(speed, relative);
    }

    /// Changes how many bars are available to reveal (for example while history backfill is
    /// still arriving). Revealed bars are clamped to availability.
    pub fn set_available(&mut self, available: usize, now_ms: i64) {
        if !self.active {
            return;
        }
        let relative = self.relative_ms(now_ms);
        self.last_clock_ms = self.last_clock_ms.max(now_ms);
        self.scheduler.set_available(available, relative);
    }

    /// Changes the total number of bars in the replayed series.
    pub fn set_total(&mut self, total: usize, now_ms: i64) {
        if !self.active {
            return;
        }
        let relative = self.relative_ms(now_ms);
        self.last_clock_ms = self.last_clock_ms.max(now_ms);
        self.scheduler.set_total(total, relative);
    }

    /// Seeks to a revealed-bar count (clamped to total and availability).
    pub fn seek(&mut self, revealed: usize, now_ms: i64) {
        if !self.active {
            return;
        }
        let relative = self.relative_ms(now_ms);
        self.last_clock_ms = self.last_clock_ms.max(now_ms);
        self.scheduler.seek(revealed, relative);
    }

    /// Read-only view over the revealed bars of `bars`.
    pub fn view<'a>(&self, bars: &'a [ClosedBar]) -> ReplayView<'a> {
        self.scheduler.view(bars)
    }

    /// Buffers a live update received while replay is active. Nothing is applied to the chart,
    /// studies or alerts until replay exits.
    pub fn buffer_update(&mut self, update: BarUpdate) {
        if !self.active {
            return;
        }
        match update {
            BarUpdate::Closed(_, bar) => {
                if let Some(last) = self.buffer.closed.last()
                    && bar.time() <= last.time()
                {
                    self.buffer.dropped += 1;
                    return;
                }
                self.buffer.closed.push(bar);
            }
            BarUpdate::Forming(_, bar) => {
                if let Some(last) = self.buffer.closed.last()
                    && bar.time() <= last.time()
                {
                    self.buffer.dropped += 1;
                    return;
                }
                match &self.buffer.forming {
                    Some(current) if bar.time() < current.time() => {
                        self.buffer.dropped += 1;
                    }
                    _ => self.buffer.forming = Some(bar),
                }
            }
        }
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian civil date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Parses a `YYYY-MM-DD` civil date into UTC epoch milliseconds at 00:00:00Z.
pub fn parse_date_utc_ms(text: &str) -> Result<i64, String> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return Err(String::from(
            "Use YYYY-MM-DD, Unix epoch milliseconds or a bar number.",
        ));
    }
    let year: i64 = text[0..4]
        .parse()
        .map_err(|_| String::from("Date year must be four digits."))?;
    let month: u32 = text[5..7]
        .parse()
        .map_err(|_| String::from("Date month must be two digits."))?;
    let day: u32 = text[8..10]
        .parse()
        .map_err(|_| String::from("Date day must be two digits."))?;
    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) {
        return Err(String::from("Date is out of range."));
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    if day == 0 || day > max_day {
        return Err(String::from(
            "Date does not exist (check the month and day).",
        ));
    }
    let days = days_from_civil(year, month, day);
    Ok(days.saturating_mul(86_400_000))
}

/// Resolves the replay start/jump input into a revealed-bar count clamped to `1..=total`.
///
/// Accepted forms: `YYYY-MM-DD` (UTC midnight; first bar at or after that instant), Unix epoch
/// milliseconds (values `>= 10_000_000_000`), or a 1-based bar number.
pub fn resolve_revealed(input: &str, bars: &[ClosedBar]) -> Result<usize, String> {
    let total = bars.len();
    if total == 0 {
        return Err(String::from("No bars are loaded to replay."));
    }
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(String::from(
            "Enter YYYY-MM-DD, Unix epoch milliseconds or a bar number.",
        ));
    }
    if trimmed.len() == 10 && trimmed.as_bytes()[4] == b'-' && trimmed.as_bytes()[7] == b'-' {
        let ms = parse_date_utc_ms(trimmed)?;
        return Ok(revealed_for_time(bars, ms));
    }
    let value: u64 = trimmed
        .parse()
        .map_err(|_| String::from("Enter YYYY-MM-DD, Unix epoch milliseconds or a bar number."))?;
    if value >= UNIX_MS_THRESHOLD {
        let ms = i64::try_from(value).map_err(|_| String::from("Timestamp is out of range."))?;
        Ok(revealed_for_time(bars, ms))
    } else {
        let bar_number = value.max(1);
        let clamped =
            usize::try_from(bar_number.min(MAX_REPLAY_START_BARS as u64)).unwrap_or(total);
        Ok(clamped.clamp(1, total))
    }
}

fn revealed_for_time(bars: &[ClosedBar], time_ms: i64) -> usize {
    let total = bars.len();
    if total == 0 {
        return 0;
    }
    let index = bars.partition_point(|bar| bar.time() < time_ms);
    if index >= total {
        total
    } else {
        (index + 1).clamp(1, total)
    }
}

/// Formats the cursor bar time for the replay bar in the display timezone.
pub fn format_cursor_time(time_ms: i64, timezone: &str) -> String {
    let tz = TimeZone::bundled(timezone).unwrap_or_else(TimeZone::utc);
    tz.format(time_ms, "%Y-%m-%d %H:%M")
}
