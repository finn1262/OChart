//! Candle-close countdown formatting shared by the renderer, the app shell and tests.
//!
//! The engine never reads a clock: the app computes the remaining milliseconds until the
//! current candle closes and stores them on [`Chart::countdown`](crate::Chart::countdown) every
//! frame. Formatting is a pure function so it is deterministic and unit-testable.

/// Formats a remaining-time duration as countdown text sized to fit the price axis.
///
/// - `>= 1 day`: `Xd HH:MM` (unpadded days, two-digit hours and minutes);
/// - `>= 1 hour`: `HH:MM:SS`;
/// - otherwise: `MM:SS`.
///
/// The remainder is rounded up to the next whole second so a positive remainder never shows
/// `00:00` before the candle closes; zero and negative remainders show `00:00`.
///
/// ```
/// use ochart_engine::format_countdown;
/// assert_eq!(format_countdown(59_000), "00:59");
/// assert_eq!(format_countdown(3_661_000), "01:01:01");
/// assert_eq!(format_countdown(2 * 86_400_000 + 3_600_000), "2d 01:00");
/// ```
pub fn format_countdown(remaining_ms: i64) -> String {
    let clamped = remaining_ms.max(0);
    let secs = ((i128::from(clamped) + 999) / 1000).min(i128::from(i64::MAX)) as i64;
    if secs >= 86_400 {
        let days = secs / 86_400;
        let hours = (secs % 86_400) / 3_600;
        let minutes = (secs % 3_600) / 60;
        format!("{days}d {hours:02}:{minutes:02}")
    } else if secs >= 3_600 {
        format!(
            "{:02}:{:02}:{:02}",
            secs / 3_600,
            (secs % 3_600) / 60,
            secs % 60
        )
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_every_range_and_fits_the_price_axis() {
        assert_eq!(format_countdown(0), "00:00");
        assert_eq!(format_countdown(-5_000), "00:00");
        assert_eq!(format_countdown(1), "00:01");
        assert_eq!(format_countdown(999), "00:01");
        assert_eq!(format_countdown(1_000), "00:01");
        assert_eq!(format_countdown(1_001), "00:02");
        assert_eq!(format_countdown(59_000), "00:59");
        assert_eq!(format_countdown(59_001), "01:00");
        assert_eq!(format_countdown(60_000), "01:00");
        assert_eq!(format_countdown(3_599_000), "59:59");
        assert_eq!(format_countdown(3_600_000), "01:00:00");
        assert_eq!(format_countdown(3_661_000), "01:01:01");
        assert_eq!(format_countdown(86_399_000), "23:59:59");
        assert_eq!(format_countdown(86_400_000), "1d 00:00");
        assert_eq!(format_countdown(i64::MAX), {
            // i64::MAX ms is far beyond any timeframe; formatting must stay finite.
            let secs = (i128::from(i64::MAX) + 999) / 1000;
            format!(
                "{}d {:02}:{:02}",
                secs / 86_400,
                (secs % 86_400) / 3_600,
                (secs % 3_600) / 60
            )
        });
    }

    #[test]
    fn every_timeframe_renders_a_short_label() {
        for duration in [
            60_000i64,
            300_000,
            900_000,
            1_800_000,
            3_600_000,
            14_400_000,
            86_400_000,
            604_800_000,
        ] {
            for remaining in [duration, duration - 1, duration / 2 + 333, 1_000, 1] {
                let label = format_countdown(remaining);
                assert!(
                    label.chars().count() <= 10,
                    "{label:?} too wide for {remaining}ms"
                );
            }
        }
    }
}
