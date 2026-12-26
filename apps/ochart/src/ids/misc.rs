//! Remaining small widget ids.

use super::*;

/// Retry button shown in the header of a pane whose live feed is OFFLINE after exhausting
/// reconnect attempts.
pub fn pane_feed_retry(index: usize) -> Id {
    pane_header(index).child("feed_retry")
}
