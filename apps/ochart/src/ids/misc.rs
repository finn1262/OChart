//! Remaining small widget ids.

use super::*;

/// Retry button shown in the header of a pane whose live feed is OFFLINE (for example after
/// a failed history refresh; transient socket failures reconnect automatically).
pub fn pane_feed_retry(index: usize) -> Id {
    pane_header(index).child("feed_retry")
}
