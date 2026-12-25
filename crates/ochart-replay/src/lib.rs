//! Deterministic market replay: a cursor/view pair that exposes only bars up to the replay
//! cursor and an elapsed-time scheduler that decides how many bars are revealed as wall-clock
//! time passes.
//!
//! # Semantics
//!
//! - [`ReplayView`] is a read-only window over closed bars. It exposes only
//!   `bars[..revealed]`; the cursor bar (the last visible bar) is treated as closed. Nothing past
//!   the cursor is reachable through safe methods, so studies and alerts that consume a view can
//!   never look ahead. Live/forming bars are not represented by this crate at all and must stay
//!   buffered outside the replay view.
//! - [`ReplayScheduler`] computes the number of revealed bars from elapsed wall-clock time:
//!   `revealed = anchor_revealed + floor((now - anchor_ms) * speed / base_interval_ms)`, clamped
//!   to the bars that are available. Timer ticks only wake the scheduler; a delayed tick, a
//!   sleep or a stall therefore never skips or duplicates a bar because the next call catches up
//!   to the same wall-clock position. Pausing stops reveals immediately.
//! - When the reveal target reaches the end of the loaded series the scheduler pauses itself
//!   (auto-pause). When the target reaches the end of the bars that are currently available but
//!   more bars exist in the series (`available < total`), the scheduler reports
//!   `buffering = true` and holds the cursor. Calling [`ReplayScheduler::set_available`] as more
//!   history arrives resumes revealing from that moment without skipping or duplicating bars.
//!
//! # Example
//!
//! ```
//! use ochart_core::ClosedBar;
//! use ochart_replay::{ReplayScheduler, Speed};
//!
//! let bars: Vec<ClosedBar> = (0..10)
//!     .map(|index| {
//!         let price = 100.0 + index as f64;
//!         ClosedBar::new(index * 60_000, price, price + 1.0, price - 1.0, price + 0.5, 10.0)
//!             .expect("valid bar")
//!     })
//!     .collect();
//! let mut scheduler = ReplayScheduler::new(bars.len());
//! scheduler.play(0);
//! assert_eq!(scheduler.advance(2_500), 2);
//! let view = scheduler.view(&bars);
//! assert_eq!(view.len(), 2);
//! assert_eq!(view.last().map(ClosedBar::time), Some(60_000));
//! scheduler.set_speed(Speed::X2, 2_500);
//! assert_eq!(scheduler.advance(3_500), 2);
//! ```
//!
//! See `docs/engine.md` for the app-level replay flow.

#![forbid(unsafe_code)]

mod cursor;
mod scheduler;
mod view;

pub use cursor::{ReplayCursor, Speed};
pub use scheduler::{DEFAULT_BASE_INTERVAL_MS, ReplayScheduler};
pub use view::ReplayView;
