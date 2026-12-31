//! Core OChart domain types and invariants.
//!
//! This crate owns the market-data vocabulary shared by every product crate: UTC epoch-millisecond
//! time, supported timeframes, validated closed and forming bars, canonical series keys and bar
//! updates. It also provides std-only civil-time and numeric-formatting helpers, including a
//! bundled subset of the public-domain IANA timezone database.
//!
//! The crate does no IO, OS calls, UI logic, threading or network access.

#![forbid(unsafe_code)]

mod bar;
pub mod civil;
pub mod format;
mod market;
mod series;
mod timeframe;
mod trade;

pub use bar::{BarError, BarUpdate, ClosedBar, FormingBar, Time};
pub use civil::{
    DateTime, TimeZone, TimeZoneError, Weekday, civil_from_days, days_from_civil, format_datetime,
    utc_parts, weekday_from_days,
};
pub use market::{ContractStyle, Expiry, ExpiryError, MarketType, VolumeUnit};
pub use series::{SeriesKey, SeriesKeyError};
pub use timeframe::{
    MAX_DAYS_PER_BAR, MAX_HOURS_PER_BAR, MAX_MINUTES_PER_BAR, MAX_MONTHS_PER_BAR,
    MAX_RANGES_PER_BAR, MAX_SECONDS_PER_BAR, MAX_TICKS_PER_BAR, MIN_DAYS_PER_BAR,
    MIN_HOURS_PER_BAR, MIN_MINUTES_PER_BAR, MIN_MONTHS_PER_BAR, MIN_RANGES_PER_BAR,
    MIN_SECONDS_PER_BAR, MIN_TICKS_PER_BAR, MIN_WEEKS_PER_BAR, SessionCalendar, Timeframe,
    TimeframeParseError,
};
pub use trade::{Trade, TradeError, TradeSide};
