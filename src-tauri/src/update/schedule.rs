//! When the hourly checks run: on the hour (xx:00:00).
//!
//! Hours are counted from the Unix epoch, so they turn with the clock's
//! except in time zones a fraction of an hour away from UTC (there, at
//! the half or quarter hour): the standard library has no time zones.

use std::time::Duration;

/// The longest wait between two looks at the clock.
const LOOK: u64 = 60;

/// The hour `secs` (seconds since the Unix epoch) falls in.
pub fn hour(secs: u64) -> u64 {
    secs / 3600
}

/// How long to wait at `secs` before looking at the clock again: until the
/// next hour, but no longer than a minute, since a computer asleep or a
/// clock set forward makes a long wait miss the hour.
pub fn wait(secs: u64) -> Duration {
    Duration::from_secs((3600 - secs % 3600).min(LOOK))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_on_the_hour() {
        let at = |h: u64, m: u64, s: u64| h * 3600 + m * 60 + s;
        assert_eq!(hour(at(5, 59, 59)), 5);
        assert_eq!(hour(at(6, 0, 0)), 6);
        assert_eq!(wait(at(5, 59, 59)), Duration::from_secs(1));
        assert_eq!(wait(at(5, 59, 0)), Duration::from_secs(60));
        // A long wait is cut short, to notice a clock that jumped or a
        // computer that slept through the hour.
        assert_eq!(wait(at(6, 0, 0)), Duration::from_secs(60));
        assert_eq!(wait(at(6, 30, 0)), Duration::from_secs(60));
    }
}
