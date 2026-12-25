//! Wall-clock abstraction used for webhook timestamps and signatures.

use std::time::{SystemTime, UNIX_EPOCH};

/// Wall-clock time source returning UTC Unix epoch milliseconds.
///
/// Unlike the monotonic millisecond clock in `ochart_net` (used for rate limiting), webhook
/// signatures and logs require wall-clock epoch time. Tests implement this trait with a fixed
/// counter for deterministic timestamps.
pub trait AlertClock {
    /// Returns the current UTC time in milliseconds since the Unix epoch.
    fn now_unix_ms(&self) -> i64;
}

/// System wall clock backed by [`std::time::SystemTime`].
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemAlertClock;

impl AlertClock for SystemAlertClock {
    fn now_unix_ms(&self) -> i64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
            Err(error) => -i64::try_from(error.duration().as_millis()).unwrap_or(i64::MAX),
        }
    }
}
