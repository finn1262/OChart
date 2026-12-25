//! Core OChart domain types and invariants.
//!
//! This crate owns the market-data vocabulary shared by every product crate: UTC epoch-millisecond
//! time, supported timeframes, validated closed and forming bars, canonical series keys and bar
//! updates. It performs no IO, OS calls, UI logic, threading or network access.

#![forbid(unsafe_code)]

mod bar;
mod series;
mod timeframe;

pub use bar::{BarError, BarUpdate, ClosedBar, FormingBar, Time};
pub use series::{SeriesKey, SeriesKeyError};
pub use timeframe::{Timeframe, TimeframeParseError};
