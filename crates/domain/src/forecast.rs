use crate::RecoveryOptions;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Work that runs side by side once the program is busy. "Automatic" starts
/// at least there.
const AT_ONCE: u64 = 8;
/// Questions the server answers for each item, and for each check of it.
const QUESTIONS: u64 = 10;
const QUESTIONS_PER_CHECK: u64 = 3;

/// What the connection to Google Photos was able to do. Speeds are bytes per
/// second.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    pub at_ms: i64,
    pub round_trip_ms: u64,
    pub download: u64,
    pub upload: u64,
}

impl Connection {
    /// About how long a recovery takes. The items go down and up again, and
    /// down once more when the copy is compared. `settle` lies between the two
    /// checks; items wait for it side by side. Until recovery is `proven` for
    /// the account, the first item goes alone and gets every check.
    pub fn recovery_time(&self, options: &RecoveryOptions, items: u64, bytes: u64, settle: Duration, proven: bool) -> Duration {
        if items == 0 {
            return Duration::ZERO;
        }
        let one = bytes as f64 / items as f64;
        let down = |bytes: f64, again: bool| bytes * if again { 2. } else { 1. } / self.download.max(1) as f64;
        let up = |bytes: f64| bytes / self.upload.max(1) as f64;
        let answers = |checks: u8| (QUESTIONS + QUESTIONS_PER_CHECK * u64::from(checks)) as f64 * self.round_trip_ms as f64 / 1000.;
        let settle = settle.as_secs_f64();
        let alone = |again: bool, checks: u8| down(one, again) + up(one) + answers(checks) + if checks > 1 { settle } else { 0. };

        let first = if proven { 0. } else { alone(true, 2) };
        let rest = items - u64::from(!proven);
        let mut seconds = first;
        if rest > 0 {
            let (all, again, checks) = (one * rest as f64, options.deep_verify, options.checks);
            // Both directions work at once, so the slower one decides.
            let moving = down(all, again).max(up(all)) + answers(checks) * rest as f64 / AT_ONCE as f64;
            seconds += (moving + if checks > 1 { settle } else { 0. }).max(alone(again, checks));
        }
        Duration::try_from_secs_f64(seconds).unwrap_or(Duration::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;
    const SETTLE: Duration = Duration::from_secs(120);

    fn seconds(level: u8, items: u64, proven: bool) -> u64 {
        let connection = Connection { at_ms: 0, round_trip_ms: 80, download: 10 * MB, upload: 10 * MB };
        let mut options = RecoveryOptions::default();
        options.set_level(level);
        connection.recovery_time(&options, items, items * 100 * MB, SETTLE, proven).as_secs()
    }

    #[test]
    fn more_checks_take_longer_and_the_ending_costs_nothing() {
        for items in [2, 10, 1000] {
            let times: Vec<_> = (1..=7).map(|level| seconds(level, items, true)).collect();
            assert_eq!((times[0], times[2], times[4]), (times[1], times[3], times[5]));
            assert!(times[0] < times[2] && times[2] < times[4] && times[5] == times[6], "{times:?}");
        }
        // 1000 items of 10 s each way, and their questions.
        assert_eq!(seconds(1, 1000, true), 10_000 + 100);
        assert_eq!(seconds(3, 1000, true), 20_000 + 130);
    }

    #[test]
    fn one_item_goes_step_by_step_and_the_first_gets_every_check() {
        assert_eq!(seconds(1, 1, true), 20);
        assert_eq!(seconds(1, 1, false), 30 + 1 + 120);
        assert_eq!(seconds(1, 0, false), 0);
        assert!(seconds(1, 100, false) > seconds(1, 100, true) + 120);
    }
}
